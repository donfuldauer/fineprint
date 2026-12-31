// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native effects in which several players take part at once, and those that change the text of
//! an object or give it the abilities of another one (REQ-DSL-010, REQ-DSL-012).
use super::replacement::text;
use super::*;
use crate::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse, ChoiceValue,
    PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::effects::{self, EffectHost, ObjectChoice, Prohibited, StateHost};
use crate::events::EventBatch;
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use crate::memory::ChoiceValue as Stored;
use fineprint_dsl::ability::Layer;
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST};
use fineprint_dsl::text::RewritableCategory;
use serde::de::DeserializeOwned;

pub(super) type Params = std::collections::BTreeMap<String, serde_json::Value>;

const COLOR_WORDS: [&str; 5] = ["white", "blue", "black", "red", "green"];
pub(super) const BASIC_LAND_TYPES: [&str; 5] = ["Plains", "Island", "Swamp", "Mountain", "Forest"];

pub(super) fn invalid() -> Interrupt {
    broken("invalid parameter of a native effect")
}

/// REQ-ING-008. A parameter that is missing, unknown or unreadable in every state of a match, so a
/// trial blames the definition for it.
fn malformed() -> Interrupt {
    broken("malformed parameter of a native effect")
}

pub(super) fn read<T: DeserializeOwned>(params: &Params, key: &str) -> Result<T, Interrupt> {
    serde_json::from_value(params.get(key).ok_or_else(malformed)?.clone()).map_err(|_| malformed())
}

/// The value of an optional member.
pub(super) fn read_opt<T: DeserializeOwned>(
    params: &Params,
    key: &str,
) -> Result<Option<T>, Interrupt> {
    params.get(key).map(|_| read(params, key)).transpose()
}

pub(super) fn only(params: &Params, allowed: &[&str]) -> Result<(), Interrupt> {
    if params.keys().all(|k| allowed.contains(&k.as_str())) {
        Ok(())
    } else {
        Err(malformed())
    }
}

/// CR 612.2, 612.2a. The words of `category` that an effect can put into a text.
fn words_of(category: RewritableCategory) -> Result<Vec<String>, Interrupt> {
    let list = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect();
    match category {
        RewritableCategory::ColorWord => Ok(list(&COLOR_WORDS)),
        RewritableCategory::BasicLandType => Ok(list(&BASIC_LAND_TYPES)),
        RewritableCategory::CreatureType => {
            let vocab = RulesVocabulary::bundled().map_err(|_| invalid())?;
            Ok(vocab
                .subtype_groups
                .iter()
                .filter(|g| g.card_types.iter().any(|t| t == "Creature"))
                .flat_map(|g| g.subtypes.iter().cloned())
                .collect())
        }
        _ => Err(invalid()),
    }
}

impl World {
    pub(super) fn native_objects(
        &self,
        ctx: &EvalContext,
        params: &Params,
        key: &str,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let selector: ObjectSelectorAST = read(params, key)?;
        Ok(interp::select_objects(self, ctx, &selector)
            .map_err(|_| invalid())?
            .items)
    }

    /// The players a native effect names, in turn order: a selector, or a test of each player.
    pub(super) fn native_players(
        &self,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<Vec<PlayerId>, Interrupt> {
        let named = params.get("players").ok_or_else(malformed)?;
        if named.get("pred").or_else(|| named.get("op")).is_some() {
            let test: PredicateAST = read(params, "players")?;
            let everyone = PlayerSelectorAST::Players(PlayerGroup::AllPlayers);
            let mut met = Vec::new();
            for player in effects::players_of(self, ctx, &everyone)? {
                if interp::eval_predicate_player(self, ctx, &test, player).map_err(|_| invalid())? {
                    met.push(player);
                }
            }
            return Ok(met);
        }
        effects::players_of(self, ctx, &read::<PlayerSelectorAST>(params, "players")?)
    }

    /// Carries out the native effect `id` of this module.
    pub(super) fn run_shared_native(
        &mut self,
        id: &str,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        match id {
            "native.text.change" => self.change_text(choices, ctx, params),
            "native.life.redistribute" => self.redistribute_life(choices, ctx, params),
            "native.zone.random_pile" => self.sacrifice_random_pile(choices, ctx, params),
            "native.control.pass" => self.pass_control(choices, ctx, params),
            "native.choice.numbers" => self.number_of_each(choices, ctx, params),
            "native.permanent.reveal_face_down" => self.reveal_face_down(choices, ctx, params),
            "native.player.keep" => self.keep_player(ctx, params),
            "native.ability.gain" => self.gain_activations(ctx, params),
            "native.action.discard_or_sacrifice" => self.discard_or_sacrifice(choices, ctx, params),
            "native.copy.abilities" => self.copy_abilities(choices, ctx, params),
            "native.stack.choose_new_targets" => self.retarget_stack(choices, ctx, params),
            "native.zone.sacrifice_and_return" => self.sacrifice_and_return(choices, ctx, params),
            "native.zone.return_in_untap_step" => self.return_in_untap_step(ctx, params),
            "native.choice.divided" if params.is_empty() => {
                self.note_division();
                Ok(())
            }
            "native.choice.divided" => Err(malformed()),
            _ => Err(invalid()),
        }
    }

    // CR 612.1, 612.2, 613.1c. The words are chosen as the effect is carried out. A spell keeps
    // its instructions and its targets on the stack, so they change there too.
    fn change_text(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects", "words", "duration", "except", "to"])?;
        let categories: Vec<RewritableCategory> = read(params, "words")?;
        let duration = read_opt(params, "duration")?.unwrap_or(DurationAST::Permanent);
        let except: Vec<String> = read_opt(params, "except")?.unwrap_or_default();
        let fixed: Option<String> = read_opt(params, "to")?;
        let mut domains = Vec::new();
        for category in categories {
            domains.push((category, words_of(category)?));
        }
        let known = |word: &String| domains.iter().any(|(_, words)| words.contains(word));
        if domains.is_empty() || !except.iter().chain(&fixed).all(known) {
            return Err(invalid());
        }
        let source = ctx.source.ok_or_else(invalid)?;
        let mut objects = self.native_objects(ctx, params, "objects")?;
        objects.retain(|id| {
            self.zones
                .object(*id)
                .is_some_and(|o| matches!(o.zone.kind(), ZoneKind::Battlefield | ZoneKind::Stack))
        });
        if objects.is_empty() {
            return Ok(());
        }
        let all = domains.iter().flat_map(|(_, words)| words.iter().cloned());
        let old = text(
            choices,
            ctx.controller,
            source,
            "ANCHOR_WORD",
            all.collect(),
        )?;
        let (category, words) = domains
            .into_iter()
            .find(|(_, words)| words.contains(&old))
            .ok_or_else(invalid)?;
        let new = match fixed {
            Some(word) => word,
            None => {
                let others = words
                    .into_iter()
                    .filter(|w| *w != old && !except.contains(w));
                text(
                    choices,
                    ctx.controller,
                    source,
                    "ANCHOR_WORD",
                    others.collect(),
                )?
            }
        };
        let words = (category, old.as_str(), new.as_str());
        for id in &objects {
            if let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == *id) {
                crate::layers::reword(&mut entry.instructions, words);
                if let Some(slots) = self.play.slots.get_mut(id) {
                    crate::layers::reword(slots, words);
                }
            }
        }
        let modification = LayerModification::RewriteText {
            category,
            from: old.clone(),
            to: new.clone(),
        };
        self.affect(ctx, &objects, Layer::L3, modification, &duration)?;
        self.refresh_statics(&objects)
    }

    /// Registers one resolved effect on `objects` that ends with `duration`.
    pub(super) fn affect(
        &mut self,
        ctx: &EvalContext,
        objects: &[ObjectId],
        layer: Layer,
        modification: LayerModification,
        duration: &DurationAST,
    ) -> Result<(), Interrupt> {
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = ContinuousEffect {
            source: ctx.source,
            controller: ctx.controller,
            timestamp,
            layer,
            is_cda: false,
            origin: EffectOrigin::Resolved,
            affected: Affected::Objects(objects.iter().copied().collect()),
            modification,
        };
        let id = self
            .game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))?;
        self.expire_effect(id, duration)
            .map_err(|e| failure(e.to_string()))
    }

    // CR 119.5, 119.7. Each player gets one of the life totals. If one of them can't gain or lose
    // the life for it, nothing happens, as in an exchange (CR 701.12c).
    fn redistribute_life(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players"])?;
        let source = ctx.source.ok_or_else(invalid)?;
        let mut players = Vec::new();
        for p in self.native_players(ctx, params)? {
            players.push((p, self.game.player(p).map_or(0, |state| state.life())));
        }
        let mut left: Vec<i64> = players.iter().map(|(_, life)| *life).collect();
        let mut events = Vec::new();
        for (player, life) in players {
            // The player's own total comes first, so that the default changes nothing.
            let mut offered = vec![];
            for n in left
                .iter()
                .filter(|n| **n == life)
                .chain(left.iter().filter(|n| **n != life))
            {
                let n = n.to_string();
                if !offered.contains(&n) {
                    offered.push(n);
                }
            }
            let chosen = match offered.as_slice() {
                [one] => one.clone(),
                _ => text(choices, ctx.controller, source, "ANCHOR_WORD", offered)?,
            };
            let total: i64 = chosen.parse().map_err(|_| invalid())?;
            let at = left.iter().position(|n| *n == total).ok_or_else(invalid)?;
            left.remove(at);
            let delta = total.saturating_sub(life);
            if delta > 0 && self.prohibited(&Prohibited::GainLife(player))
                || delta < 0 && self.prohibited(&Prohibited::LoseLife(player))
            {
                return Ok(());
            }
            if delta != 0 {
                events.push(GameEvent::LifeChange { player, delta });
            }
        }
        self.emit_all(choices, events)
    }

    pub(super) fn emit_all(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        events: Vec<GameEvent>,
    ) -> Result<(), Interrupt> {
        if !events.is_empty() {
            self.emit(choices, EventBatch::from_events(events))?;
        }
        Ok(())
    }

    // CR 101.4, 608.2e. Every player makes the piles before chance picks one for each, and what is
    // in them is sacrificed at once.
    fn sacrifice_random_pile(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "objects", "piles"])?;
        self.note_division();
        let number: u8 = read(params, "piles")?;
        if !(2..=10).contains(&number) {
            return Err(invalid());
        }
        let objects = self.native_objects(ctx, params, "objects")?;
        let mut separated = Vec::new();
        for player in self.native_players(ctx, params)? {
            let mut rest: Vec<ObjectId> = objects
                .iter()
                .copied()
                .filter(|id| self.live_controller(*id) == Some(player))
                .collect();
            let mut piles = Vec::new();
            for _ in 1..number {
                let pile = effects::choose_objects(
                    self,
                    choices,
                    ctx,
                    ObjectChoice {
                        spec: None,
                        default_chooser: player,
                        candidates: rest.clone(),
                        min: 0,
                        max: usize::MAX,
                        cr: "CR 608.2d",
                    },
                )?;
                rest.retain(|id| !pile.contains(id));
                piles.push(pile);
            }
            piles.push(rest);
            separated.push(piles);
        }
        let mut gone = Vec::new();
        for mut piles in separated {
            let at =
                usize::try_from(self.random_below(u64::from(number))).map_err(|_| invalid())?;
            gone.append(&mut piles[at]);
        }
        gone.retain(|id| !self.prohibited(&Prohibited::Sacrifice(*id)));
        let events = gone
            .into_iter()
            .map(|object| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Sacrifice,
            })
            .collect();
        self.emit_all(choices, events)
    }

    // CR 101.4, 608.2d. The controller of the effect picks one of the objects of every player,
    // and all of them change hands together.
    fn pass_control(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects", "to"])?;
        let left = match params.get("to").and_then(|v| v.as_str()) {
            Some("LEFT") => true,
            Some("RIGHT") => false,
            _ => return Err(invalid()),
        };
        let here = InterpEnv::players(self);
        let seats: Vec<PlayerId> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|p| here.contains(p))
            .collect();
        let objects = self.native_objects(ctx, params, "objects")?;
        let mut changes = Vec::new();
        for (at, &giver) in seats.iter().enumerate() {
            // The turn goes to the left.
            let step = if left { 1 } else { seats.len() - 1 };
            let taker = seats[(at + step) % seats.len()];
            let candidates: Vec<ObjectId> = objects
                .iter()
                .copied()
                .filter(|id| self.live_controller(*id) == Some(giver))
                .collect();
            if taker == giver || candidates.is_empty() {
                continue;
            }
            let chosen = effects::choose_objects(
                self,
                choices,
                ctx,
                ObjectChoice {
                    spec: None,
                    default_chooser: ctx.controller,
                    candidates,
                    min: 1,
                    max: 1,
                    cr: "CR 608.2d",
                },
            )?;
            changes.extend(chosen.into_iter().map(|id| (id, taker)));
        }
        if changes.is_empty() {
            return Ok(());
        }
        self.change_control(&changes, &DurationAST::Permanent, ctx.source)
            .map_err(Interrupt::Error)
    }

    // CR 101.4, 706.3. A number of each player, a secret choice or the result of a die. All of
    // them are known once the last one is there.
    fn number_of_each(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "store", "max", "sides"])?;
        let store: String = read(params, "store")?;
        let source = ctx.source.ok_or_else(invalid)?;
        if store.trim().is_empty() || store.contains(['$', '.']) {
            return Err(invalid());
        }
        let most: Option<u32> = read_opt(params, "max")?;
        let sides: Option<u32> = read_opt(params, "sides")?;
        let players = self.native_players(ctx, params)?;
        let mut numbers = Vec::new();
        for player in players {
            let number = match (most, sides) {
                (Some(max), None) if max > 0 => {
                    let default = ChoiceResponse::SubmitChoiceValue {
                        value: ChoiceValue::Number(0),
                    };
                    let max = u64::from(max);
                    let request = PendingChoiceRequest {
                        request_id: choices.next_request_id(),
                        chooser: player,
                        choice_type: default.choice_type(),
                        reason: ChoiceReason {
                            cr: "CR 608.2d".into(),
                            source: Some(source),
                        },
                        min: 0,
                        max,
                        hidden: true,
                        reveal_to: vec![],
                        default_on_timeout: default,
                        options: ChoiceOptions::Validator(ValidatorContract {
                            min: 0,
                            max,
                            rule: ValidatorRule::IntegerRange,
                        }),
                        payload: ChoicePayload::ChooseOptionOrValue {
                            option_type: "NUMBER".into(),
                            allowed: AllowedValues::Range,
                        },
                    };
                    match choices.ask(request)? {
                        ChoiceResponse::SubmitChoiceValue {
                            value: ChoiceValue::Number(n),
                        } => n,
                        _ => return Err(failure("expected a number".into())),
                    }
                }
                (None, Some(sides)) if sides > 0 => {
                    effects::roll_one(self, choices, ctx, player, sides)?
                }
                _ => return Err(invalid()),
            };
            numbers.push((player, number));
        }
        let memory = self.memories.get_mut_or_default(source);
        for (player, number) in &numbers {
            // The key that `<store>.$p` stands for.
            let key = format!("{store}.player.{}", player.get());
            memory.set_choice(&key, Stored::Number(*number));
        }
        let all = || numbers.iter().map(|(_, n)| *n);
        for (key, number) in [("highest", all().max()), ("lowest", all().min())] {
            memory.set_choice(
                &format!("{store}.{key}"),
                Stored::Number(number.unwrap_or(0)),
            );
        }
        Ok(())
    }

    // CR 701.20a, 708.5. The card is shown. It stays face down unless its type allows more.
    fn reveal_face_down(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects", "mayTurnUpIf"])?;
        let wanted: Option<String> = read_opt(params, "mayTurnUpIf")?;
        if let Some(wanted) = &wanted {
            let vocab = RulesVocabulary::bundled().map_err(|_| invalid())?;
            if !vocab.card_types.contains(wanted) {
                return Err(invalid());
            }
        }
        for id in self.native_objects(ctx, params, "objects")? {
            let hidden = self
                .permanents
                .get(id)
                .is_some_and(|p| p.status().face_down && !p.status().phased_out);
            if !hidden {
                continue;
            }
            self.show_action_object(id)?;
            let fits = wanted.as_ref().is_some_and(|wanted| {
                self.face(id)
                    .is_some_and(|face| face.card_types.contains(wanted))
            });
            if fits && effects::ask_yes_no(choices, ctx, ctx.controller, "CR 608.2d")? {
                let mut own = ctx.clone();
                own.bindings
                    .insert("$shown".into(), vec![Referent::Object(id)]);
                let turn = serde_json::from_value(serde_json::json!({
                    "op":"TURN_FACE_UP","objects":{"ref":"BOUND","var":"$shown"}
                }))
                .map_err(|_| invalid())?;
                self.instruction(choices, &own, &turn)?;
            }
        }
        Ok(())
    }

    // CR 607.2d. The permanent keeps a player, whom its other abilities find like one who was
    // chosen as it entered.
    fn keep_player(&mut self, ctx: &EvalContext, params: &Params) -> Result<(), Interrupt> {
        only(params, &["players"])?;
        let players = self.native_players(ctx, params)?;
        let source = ctx.source.filter(|id| self.permanents.get(*id).is_some());
        if let (Some(source), [player]) = (source, players.as_slice()) {
            self.memories
                .get_mut_or_default(source)
                .set_choice("chosenPlayer", Stored::Player(*player));
            self.refresh_statics(&[source])?;
        }
        Ok(())
    }

    // CR 113.10, 201.5b, 608.2h, 613.1f. The activated abilities that an object has now, or had as
    // it last existed, are given to others.
    fn gain_activations(&mut self, ctx: &EvalContext, params: &Params) -> Result<(), Interrupt> {
        only(params, &["objects", "from", "duration"])?;
        let duration: DurationAST = read(params, "duration")?;
        let mut objects = self.native_objects(ctx, params, "objects")?;
        objects.retain(|id| self.permanents.get(*id).is_some());
        let mut given = Vec::new();
        for donor in self.native_objects(ctx, params, "from")? {
            let view = InterpEnv::object(self, donor).or_else(|| self.lki(donor));
            if let Some(view) = view.filter(|v| !v.face_down) {
                let abilities = &view.characteristics.abilities;
                given.extend(crate::layers::activations_of(donor, abilities));
            }
        }
        if objects.is_empty() {
            return Ok(());
        }
        for modification in given {
            self.affect(ctx, &objects, Layer::L6, modification, &duration)?;
        }
        Ok(())
    }

    // CR 101.4, 608.2e. Each player picks a card or a permanent, and then all of them go at once.
    fn discard_or_sacrifice(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "counted", "store"])?;
        let counted: Option<PredicateAST> = read_opt(params, "counted")?;
        let store: Option<String> = read_opt(params, "store")?;
        if counted.is_some() != store.is_some()
            || store.as_ref().is_some_and(|key| key.trim().is_empty())
        {
            return Err(invalid());
        }
        let (mut events, mut number) = (Vec::new(), 0_i64);
        for player in self.native_players(ctx, params)? {
            let mut candidates = Vec::new();
            if !self.prohibited(&Prohibited::Discard(player)) {
                candidates = self.zones.contents(ZoneId::Hand(player));
            }
            candidates.extend(self.permanents.ids().into_iter().filter(|id| {
                self.live_controller(*id) == Some(player)
                    && !self.prohibited(&Prohibited::Sacrifice(*id))
            }));
            let chosen = effects::choose_objects(
                self,
                choices,
                ctx,
                ObjectChoice {
                    spec: None,
                    default_chooser: player,
                    candidates,
                    min: 1,
                    max: 1,
                    cr: "CR 608.2d",
                },
            )?;
            for object in chosen {
                let view = InterpEnv::object(self, object).ok_or_else(invalid)?;
                if let Some(test) = &counted
                    && interp::eval_predicate_object(self, ctx, test, &view)
                        .map_err(|_| invalid())?
                {
                    number += 1;
                }
                let cause = if self.permanents.get(object).is_some() {
                    ZoneChangeCause::Sacrifice
                } else {
                    ZoneChangeCause::Discard
                };
                events.push(GameEvent::ZoneChange {
                    object,
                    request: MoveRequest::new(ZoneKind::Graveyard),
                    cause,
                });
            }
        }
        self.emit_all(choices, events)?;
        if let (Some(store), Some(source)) = (store, ctx.source) {
            self.memories
                .get_mut_or_default(source)
                .set_choice(&store, Stored::Number(number));
        }
        Ok(())
    }

    /// The other objects on the stack that `wanted` accepts, the oldest first.
    fn others_on_stack(
        &self,
        wanted: impl Fn(&crate::resolve::StackEntry) -> bool,
    ) -> Vec<Referent> {
        (self.play.stack.iter())
            .filter(|e| Some(e.id) != self.play.hooks.resolving && wanted(e))
            .map(|e| Referent::Object(e.id))
            .collect()
    }

    /// Carries out the stack instruction `step`, which names `$stack`, for `objects`.
    fn for_stack_objects(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        objects: Vec<Referent>,
        step: serde_json::Value,
    ) -> Result<(), Interrupt> {
        let step = serde_json::from_value(step).map_err(|_| invalid())?;
        for object in objects {
            let mut inner = ctx.clone();
            inner.bindings.insert("$stack".into(), vec![object]);
            self.stack_instruction(choices, &inner, &step)?;
        }
        Ok(())
    }

    // CR 707.10. All other activated and triggered abilities on the stack that the players control.
    // Mana abilities are never there.
    fn copy_abilities(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "newTargets"])?;
        let new_targets: bool = read_opt(params, "newTargets")?.unwrap_or(false);
        let players = self.native_players(ctx, params)?;
        let abilities = self.others_on_stack(|e| {
            !matches!(e.kind, crate::resolve::EntryKind::Spell(_))
                && players.contains(&e.controller)
        });
        let mut step = serde_json::json!({"op":"COPY_SPELL_OR_ABILITY",
            "objects":{"ref":"BOUND","var":"$stack"}});
        if new_targets {
            step["newTargets"] = true.into();
        }
        self.for_stack_objects(choices, ctx, abilities, step)
    }

    // CR 115.7d. The controller may choose new targets for any of the other spells and abilities
    // on the stack, or leave them as they are.
    fn retarget_stack(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &[])?;
        let objects = self.others_on_stack(|e| !e.targets.is_empty());
        let step = serde_json::json!({"op":"CHANGE_TARGETS",
            "objects":{"ref":"BOUND","var":"$stack"},
            "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"TARGET","upTo":true}});
        self.for_stack_objects(choices, ctx, objects, step)
    }

    // CR 608.2c, 701.21a. The controller of the one permanent sacrifices it, and in the same event
    // the one card comes back from their graveyard. Without both nothing happens.
    fn sacrifice_and_return(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["sacrifice", "return"])?;
        let given = self.native_objects(ctx, params, "sacrifice")?;
        let back = self.native_objects(ctx, params, "return")?;
        let (&[given], &[back]) = (given.as_slice(), back.as_slice()) else {
            return Ok(());
        };
        let Some(player) = self.live_controller(given) else {
            return Ok(());
        };
        if self.zones.object(back).map(|o| o.zone) != Some(ZoneId::Graveyard(player)) {
            return Ok(());
        }
        let mut events = Vec::new();
        if !self.prohibited(&Prohibited::Sacrifice(given)) {
            events.push(GameEvent::ZoneChange {
                object: given,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Sacrifice,
            });
        }
        events.push(GameEvent::ZoneChange {
            object: back,
            request: MoveRequest::new(ZoneKind::Battlefield),
            cause: ZoneChangeCause::Other,
        });
        self.emit_all(choices, events)
    }

    // CR 502.3. Marks the permanents: [`World::untap_returns`] finds them in that step.
    fn return_in_untap_step(
        &mut self,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects"])?;
        let label = untap_return(ctx.controller);
        for id in self.native_objects(ctx, params, "objects")? {
            if self.permanents.get(id).is_some() {
                self.permanents
                    .set_designation(id, &label, crate::state::DesignationValue::Flag)
                    .map_err(|e| failure(format!("{e:?}")))?;
            }
        }
        Ok(())
    }

    /// CR 502.3. The permanents that go to their owners' hands as `player` untaps.
    pub(super) fn untap_returns(&self, player: PlayerId) -> Vec<ObjectId> {
        let label = untap_return(player);
        let mut ids = self.permanents.ids();
        ids.retain(|&id| {
            (self.permanents.get(id))
                .is_some_and(|p| p.designation(&label).is_some() && !p.status().phased_out)
        });
        ids
    }

    /// CR 608.2. The spell or ability that is resolving made a player guess or make piles.
    pub(super) fn note_division(&mut self) {
        if self.asks_for(&[crate::interp::PILES_AND_GUESSES])
            && let Some(id) = self.play.hooks.resolving
        {
            self.play.chronicle.divisions.insert(id);
        }
    }
}

/// The mark on a permanent that is returned during the next untap step of `player`.
fn untap_return(player: PlayerId) -> String {
    format!("returnInUntap:{}", player.get())
}
