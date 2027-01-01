// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native effects for procedures of several steps that no single instruction describes: guesses,
//! offers, piles, attachments that return together, control of spells and exchanged blocks
//! (REQ-DSL-010, REQ-DSL-012).
use super::replacement::text;
use super::*;
use crate::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceValue, PendingChoiceRequest,
    ValidatorContract, ValidatorRule,
};
use crate::effects::{self, FlowHost, ObjectChoice, Remembered, StateHost, TokenHost};
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::memory::ChoiceValue as Stored;
use crate::resolve::EntryKind;
use fineprint_dsl::effect::{DurationAST, Instruction, MemoryStore};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

type Params = BTreeMap<String, Value>;

fn invalid() -> Interrupt {
    broken("invalid parameter of a native procedure")
}

/// `native.choice.guess`: a secret number from `min` to `max` that the source hasn't had before,
/// and an opponent's guess.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Guess {
    store: String,
    min: u32,
    max: u32,
}

impl Guess {
    fn sound(&self) -> bool {
        word(&self.store) && self.min <= self.max && self.max - self.min < 100
    }
}

/// `native.choice.offer`: chance picks `offered` of the modes, and the player takes one of them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    offered: usize,
    modes: Vec<Mode>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mode {
    id: String,
    effect: Vec<Instruction>,
}

impl Offer {
    fn sound(&self) -> bool {
        let ids: BTreeSet<&str> = self.modes.iter().map(|m| m.id.as_str()).collect();
        self.offered > 0
            && self.offered <= self.modes.len()
            && ids.len() == self.modes.len()
            && self
                .modes
                .iter()
                .all(|m| !m.id.trim().is_empty() && !m.effect.is_empty())
    }
}

/// `native.zone.split_piles`: each player separates their objects into two piles, and an opponent of
/// their choice chooses one of them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Piles {
    players: PlayerSelectorAST,
    objects: ObjectSelectorAST,
    chosen: String,
    others: String,
}

/// `native.attach.return_auras`: Aura cards enter together, each attached to a host of its own.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReturnAuras {
    objects: ObjectSelectorAST,
    hosts: ObjectSelectorAST,
    #[serde(default, rename = "upTo")]
    up_to: bool,
    store: Option<String>,
}

/// `native.control.spell`: control of a spell on the stack, in exchange for a permanent or not.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpellControl {
    objects: ObjectSelectorAST,
    exchange: Option<ObjectSelectorAST>,
}

/// `native.combat.exchange_blocks`: two blocking or two blocked creatures change places.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExchangeBlocks {
    objects: ObjectSelectorAST,
}

/// `native.zone.exile_noted`: a permanent is exiled with its Auras until the source leaves the
/// battlefield or becomes untapped, and its counters are noted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExileNoted {
    objects: ObjectSelectorAST,
}

/// `native.zone.return_noted`: the return that [`ExileNoted`] schedules.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReturnNoted {
    objects: ObjectSelectorAST,
    /// Absent if nothing was attached.
    attached: Option<ObjectSelectorAST>,
    counters: BTreeMap<String, i64>,
}

/// `native.spell.delay`: a spell is exiled with counters, and its controller puts it back onto the
/// stack when the last of them is gone.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DelaySpell {
    objects: ObjectSelectorAST,
    kind: String,
    counters: fineprint_dsl::expr::ValueExpressionAST,
}

/// `native.spell.put_back`: the step of [`DelaySpell`] at the beginning of an upkeep.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PutBack {
    objects: ObjectSelectorAST,
    kind: String,
}

/// `native.spell.counter_if_destroys`: a spell is countered if it would destroy one of `destroys`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CounterDestroyer {
    objects: ObjectSelectorAST,
    destroys: ObjectSelectorAST,
}

/// `native.control.play_card`: the controller of the effect controls `player` for the rest of the
/// resolution, who plays the card `objects` if able, with mana of their lands only.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlayCard {
    player: PlayerSelectorAST,
    objects: ObjectSelectorAST,
}

/// `native.spell.cast_face_down`: the controller of the effect may cast one of `objects` face down as
/// a 2/2 creature spell without paying its mana cost.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CastFaceDown {
    objects: ObjectSelectorAST,
    /// Only a card whose mana cost the mana of this payment could pay.
    paid_by: Option<PaidBy>,
    /// The creature is turned face up instead of dealing damage, being dealt damage or becoming
    /// tapped. The event then happens to it face up.
    unmasked: Option<bool>,
}

/// Whose mana [`CastFaceDown`] looks at.
#[derive(Debug, Deserialize)]
enum PaidBy {
    /// The mana spent to activate the ability that resolves.
    #[serde(rename = "ACTIVATION")]
    Activation,
}

/// How often a payment that the limits of [`PlayCard`] don't allow can be taken back.
const PLAY_ATTEMPTS: usize = 3;

/// A name of a memory key without a reserved sign.
fn word(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric())
}

fn parsed<T: DeserializeOwned>(params: Map<String, Value>) -> Option<T> {
    serde_json::from_value(Value::Object(params)).ok()
}

fn read<T: DeserializeOwned>(params: &Params) -> Result<T, Interrupt> {
    parsed(params.clone().into_iter().collect()).ok_or_else(invalid)
}

/// REQ-ING-008. Why the parameters of a native effect of this module can't be read.
pub(super) fn procedure_fault(call: &Map<String, Value>) -> Option<String> {
    let id = call.get("id")?.as_str()?;
    let params = (call.get("params").and_then(Value::as_object))
        .cloned()
        .unwrap_or_default();
    let sound = match id {
        "native.choice.guess" => parsed::<Guess>(params).is_some_and(|p| p.sound()),
        "native.choice.offer" => parsed::<Offer>(params).is_some_and(|p| p.sound()),
        "native.zone.split_piles" => parsed::<Piles>(params)
            .is_some_and(|p| word(&p.chosen) && word(&p.others) && p.chosen != p.others),
        "native.attach.return_auras" => {
            parsed::<ReturnAuras>(params).is_some_and(|p| p.store.as_deref().is_none_or(word))
        }
        "native.control.spell" => parsed::<SpellControl>(params).is_some(),
        "native.combat.exchange_blocks" => parsed::<ExchangeBlocks>(params).is_some(),
        "native.zone.exile_noted" => parsed::<ExileNoted>(params).is_some(),
        "native.zone.return_noted" => parsed::<ReturnNoted>(params).is_some(),
        "native.spell.delay" => parsed::<DelaySpell>(params).is_some_and(|p| word(&p.kind)),
        "native.spell.put_back" => parsed::<PutBack>(params).is_some_and(|p| word(&p.kind)),
        "native.spell.counter_if_destroys" => parsed::<CounterDestroyer>(params).is_some(),
        "native.spell.cast_face_down" => {
            parsed::<CastFaceDown>(params).is_some_and(|p| p.unmasked != Some(false))
        }
        "native.control.play_card" => parsed::<PlayCard>(params).is_some(),
        _ => return None,
    };
    (!sound).then(|| format!("{id}: a parameter is missing, unknown or out of range"))
}

impl World {
    /// Carries out the native effect `id` of this module.
    pub(super) fn run_procedure(
        &mut self,
        id: &str,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        match id {
            "native.choice.guess" => self.guess_number(choices, ctx, &read(params)?),
            "native.choice.offer" => self.take_offer(choices, ctx, read(params)?),
            "native.zone.split_piles" => self.split_piles(choices, ctx, &read(params)?),
            "native.attach.return_auras" => self.return_auras(choices, ctx, &read(params)?),
            "native.control.spell" => self.control_spell(ctx, &read(params)?),
            "native.combat.exchange_blocks" => {
                let of: ExchangeBlocks = read(params)?;
                match self.found(ctx, &of.objects)?.as_slice() {
                    [a, b] => self.exchange_blocks(*a, *b),
                    _ => Ok(()),
                }
            }
            "native.zone.exile_noted" => self.exile_noted(choices, ctx, &read(params)?),
            "native.zone.return_noted" => self.return_noted(choices, ctx, &read(params)?),
            "native.spell.delay" => self.delay_spells(choices, ctx, &read(params)?),
            "native.spell.put_back" => self.count_down_spells(choices, ctx, &read(params)?),
            "native.spell.counter_if_destroys" => {
                self.counter_destroyers(choices, ctx, &read(params)?)
            }
            "native.spell.cast_face_down" => self.cast_masked(choices, ctx, &read(params)?),
            "native.control.play_card" => self.make_play(choices, ctx, &read(params)?),
            _ => Err(invalid()),
        }
    }

    /// The mana that was spent to activate the ability that resolves (CR 602.2b), without what it
    /// could be spent on.
    fn activation_mana(&self, source: ObjectId) -> crate::mana::ManaPool {
        let mut pool = crate::mana::ManaPool::new();
        let history = (self.play.hooks.resolving)
            .and_then(|entry| self.memories.get(entry))
            .and_then(|m| m.spell_history());
        for ((kind, from), n) in history.into_iter().flat_map(|h| &h.mana_spent) {
            let found = crate::mana::ManaType::ALL
                .into_iter()
                .find(|t| t.as_str() == kind);
            let Some(mana) = found else { continue };
            for _ in 0..*n {
                let unit = crate::mana::ManaUnit::new(mana, source);
                pool.add(if from == "snow" { unit.snow() } else { unit });
            }
        }
        pool
    }

    // CR 601.2b, 608.2g, 708.4. The choice and its cards are seen by the caster alone.
    fn cast_masked(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        cast: &CastFaceDown,
    ) -> Result<(), Interrupt> {
        let caster = ctx.controller;
        let mut cards = self.found(ctx, &cast.objects)?;
        if let Some(PaidBy::Activation) = cast.paid_by {
            let pool = self.activation_mana(ctx.source.ok_or_else(invalid)?);
            cards.retain(|id| {
                let cost = self.face_at(*id, 0).and_then(|f| f.mana_cost.as_ref());
                cost.is_some_and(|cost| super::symbols::mana_pays(&pool, cost))
            });
        }
        let cards = self.face_down_options(caster, cards)?;
        let spec = json!({"chooser":{"ref":"CONTROLLER"},"kind":"OBJECTS","min":{"LITERAL":0},
            "max":{"LITERAL":1},"hidden":true});
        let spec = serde_json::from_value(spec).map_err(broken)?;
        let choice = ObjectChoice {
            spec: Some(&spec),
            default_chooser: caster,
            candidates: cards,
            min: 0,
            max: 1,
            cr: "CR 608.2d",
        };
        let Some(&object) = effects::choose_objects(self, choices, ctx, choice)?.first() else {
            return Ok(());
        };
        self.cast_face_down(choices, caster, object, cast.unmasked == Some(true))
    }

    /// Whether `id` is a face-down permanent that is turned face up as it would deal damage, be
    /// dealt damage or become tapped.
    fn is_masked(&self, id: ObjectId) -> bool {
        self.permanents.get(id).is_some_and(|p| {
            p.status().face_down
                && matches!(p.designation("faceDownProfile"),
                    Some(crate::state::DesignationValue::Text(t)) if t == super::resolve::MASKED)
        })
    }

    /// The masked permanents that deal damage, are dealt damage or become tapped in `events`.
    pub(super) fn masked_in<'a>(
        &self,
        events: impl Iterator<Item = &'a GameEvent>,
    ) -> BTreeSet<ObjectId> {
        let mut found = BTreeSet::new();
        for event in events {
            match event {
                GameEvent::Tap { object }
                    if self
                        .permanents
                        .get(*object)
                        .is_some_and(|p| !p.status().tapped) =>
                {
                    found.insert(*object);
                }
                GameEvent::Damage {
                    source,
                    target,
                    amount,
                    ..
                } if *amount > 0 => {
                    found.extend(*source);
                    if let crate::events::DamageTarget::Object(id) = target {
                        found.insert(*id);
                    }
                }
                _ => {}
            }
        }
        found.retain(|id| self.is_masked(*id));
        found
    }

    /// CR 614.1a, 708.8. Turns the masked permanents among `ids` face up, just before the event
    /// that they are turned face up for.
    pub(super) fn unmask(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        mut ids: BTreeSet<ObjectId>,
    ) -> Result<(), Interrupt> {
        ids.retain(|id| {
            self.is_masked(*id)
                && !self.face_up_prohibited(*id)
                && !self.face_down_is_instant_or_sorcery(*id)
        });
        if ids.is_empty() {
            return Ok(());
        }
        let events = ids.iter().map(|&object| GameEvent::TurnFaceUp { object });
        let batch = EventBatch::from_events(events.collect());
        effects::EffectHost::emit(self, choices, batch)?;
        for id in ids {
            self.as_turned_face_up(choices, id)?;
        }
        Ok(())
    }

    /// As [`World::unmask`], for events that are carried out where nobody can be asked.
    pub(super) fn unmask_unprompted(&mut self, events: &[GameEvent]) -> Result<(), Interrupt> {
        let ids = self.masked_in(events.iter());
        self.unmask(&mut ChoiceContext::auto_default(), ids)
    }

    // CR 608.2g, 724.5. The card is played as this resolves. Its type sets no timing for that, but
    // a land needs its player's turn and a land play that is left (CR 305.3).
    fn make_play(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        play: &PlayCard,
    ) -> Result<(), Interrupt> {
        let players = effects::players_of(self, ctx, &play.player)?;
        let &[player] = players.as_slice() else {
            return Ok(());
        };
        self.play.control.control_resolution(player, ctx.controller);
        choices.resolution_control = self.play.control.resolution();
        let Some(&object) = self.found(ctx, &play.objects)?.first() else {
            return Ok(());
        };
        let Some(card) = self.zones.object(object).map(|o| o.card) else {
            return Ok(());
        };
        let pool = |w: &World| {
            let mut counts: BTreeMap<crate::mana::ManaUnit, usize> = BTreeMap::new();
            for unit in w.play.pools.get(&player).map_or(&[][..], |p| p.units()) {
                *counts.entry(unit.clone()).or_default() += 1;
            }
            counts
        };
        for _ in 0..PLAY_ATTEMPTS {
            let before = self.clone();
            let held = pool(self);
            self.play.control.limit_mana(Some(player));
            let begun = self.play_from_effect(choices, player, object, ctx.source)?;
            self.play.control.limit_mana(None);
            if !begun {
                return Ok(());
            }
            // The mana has to be spent on the card, or on mana abilities that pay for it.
            let wasted = (pool(self).iter()).any(|(unit, n)| held.get(unit).unwrap_or(&0) < n);
            if wasted {
                self.go_back(before);
                continue;
            }
            let played = (self.zones.object_of_card(card)).filter(|new| *new != object);
            let Some(new) = played else {
                continue;
            };
            if self
                .zones
                .object(new)
                .is_some_and(|o| o.zone == ZoneId::Stack)
            {
                (self.play.control).control_during(new, player, ctx.controller);
            }
            return Ok(());
        }
        Ok(())
    }

    // CR 603.7b-c. The spell itself goes to exile, and what was chosen for it is kept. A copy of a
    // spell has no card that could come back.
    fn delay_spells(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        delay: &DelaySpell,
    ) -> Result<(), Interrupt> {
        for id in self.stack_entries_of(ctx, &delay.objects)? {
            let (Some(spell), Some(o)) = (self.spell_snapshot(id), self.zones.object(id)) else {
                continue;
            };
            let card = o.card;
            let holder = (self.play.stack.iter())
                .find(|e| e.id == id)
                .map_or(ctx.controller, |e| e.controller);
            effects::EffectHost::emit(
                self,
                choices,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest::new(ZoneKind::Exile),
                    cause: ZoneChangeCause::Exile,
                }]),
            )?;
            if self.zones.object(id).is_none() {
                self.pop_entry(id);
            }
            let exiled = (self.zones.object_of_card(card))
                .filter(|new| (self.zones.object(*new)).is_some_and(|o| o.zone == ZoneId::Exile));
            let Some(exiled) = exiled else {
                continue;
            };
            self.delay_spell(exiled, spell);
            let bound = |name: &str| json!({"ref":"BOUND","var":name});
            let mut own = ctx.clone();
            (own.bindings).insert("$delayed".into(), vec![Referent::Object(exiled)]);
            (own.bindings).insert("$holder".into(), vec![Referent::Player(holder)]);
            let steps = [
                json!({"op":"PUT_COUNTERS","objects":bound("$delayed"),"kind":delay.kind,
                    "count":delay.counters}),
                json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":false,
                    "captures":{"$delayed":bound("$delayed"),"$holder":bound("$holder")},
                    "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":bound("$holder")},
                    "interveningIf":{"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},
                        "lhs":{"COUNT":{"zones":["EXILE"],"pred":"SAME_AS","ref":"BOUND",
                            "var":"$delayed"}}},
                    "effect":[{"op":"NATIVE_EFFECT","id":"native.spell.put_back","version":1,
                        "params":{"objects":bound("$delayed"),"kind":delay.kind}}]}),
            ];
            for step in steps {
                let step = serde_json::from_value(step).map_err(broken)?;
                self.instruction(choices, &own, &step)?;
            }
        }
        Ok(())
    }

    fn count_down_spells(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        back: &PutBack,
    ) -> Result<(), Interrupt> {
        for id in self.found(ctx, &back.objects)? {
            let left = |w: &World| {
                w.zones.object(id).filter(|o| o.zone == ZoneId::Exile)?;
                Some(
                    w.events
                        .markers()
                        .counters(id)
                        .get(&back.kind)
                        .copied()
                        .unwrap_or(0),
                )
            };
            if left(self).is_some_and(|n| n > 0) {
                self.execute_one(GameEvent::RemoveCounters {
                    target: crate::events::CounterTarget::Object(id),
                    kind: back.kind.clone(),
                    amount: 1,
                })?;
            }
            if left(self) == Some(0) {
                self.put_back_spell(choices, id)?;
            }
        }
        Ok(())
    }

    // CR 608.2c, 701.8a. What the spell would do if it resolved now, with its targets and the
    // values chosen for it. Choices and chance during its resolution aren't foreseen.
    fn counter_destroyers(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        counter: &CounterDestroyer,
    ) -> Result<(), Interrupt> {
        let kept: BTreeSet<ObjectId> = self.found(ctx, &counter.destroys)?.into_iter().collect();
        for id in self.stack_entries_of(ctx, &counter.objects)? {
            let Some(entry) = self.play.stack.iter().find(|e| e.id == id).cloned() else {
                continue;
            };
            let mut own = super::environment::context(entry.controller, id);
            own.x = (self.play.proposals.get(&id))
                .and_then(|p| p.costs.x)
                .and_then(|x| i64::try_from(x).ok());
            for t in &entry.targets {
                let target = match t.target {
                    crate::choice::ChoiceTarget::Player(p) => Referent::Player(p),
                    crate::choice::ChoiceTarget::Object(o) => Referent::Object(o),
                };
                own.add_target(t.slot as usize, target);
            }
            self.install_links(&mut own);
            if self.destroys_one(&own, &entry.instructions, &kept)? {
                let mut bound = ctx.clone();
                (bound.bindings).insert("$countered".into(), vec![Referent::Object(id)]);
                let step = json!({"op":"COUNTER_SPELL",
                    "objects":{"ref":"BOUND","var":"$countered"}});
                let step = serde_json::from_value(step).map_err(broken)?;
                self.instruction(choices, &bound, &step)?;
            }
        }
        Ok(())
    }

    fn destroys_one(
        &self,
        ctx: &EvalContext,
        steps: &[Instruction],
        kept: &BTreeSet<ObjectId>,
    ) -> Result<bool, Interrupt> {
        for step in steps {
            let found = match step {
                Instruction::Destroy { objects, .. } => {
                    self.found(ctx, objects)?.iter().any(|&id| {
                        kept.contains(&id)
                            && !effects::EffectHost::prohibited(
                                self,
                                &effects::Prohibited::Destroy(id),
                            )
                    })
                }
                Instruction::If {
                    cond,
                    then,
                    otherwise,
                } => {
                    let holds = interp::eval_predicate_player(self, ctx, cond, ctx.controller)
                        .map_err(broken)?;
                    let taken = if holds {
                        Some(then)
                    } else {
                        otherwise.as_ref()
                    };
                    self.destroys_one(ctx, taken.map_or(&[][..], Vec::as_slice), kept)?
                }
                Instruction::FollowMove { body, .. } => self.destroys_one(ctx, body, kept)?,
                _ => false,
            };
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn found(
        &self,
        ctx: &EvalContext,
        selector: &ObjectSelectorAST,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let mut all = interp::select_objects(self, ctx, selector)
            .map_err(broken)?
            .items;
        let mut seen = BTreeSet::new();
        all.retain(|id| seen.insert(*id));
        Ok(all)
    }

    /// Asks `p` for one of the numbers `offered`. A `hidden` answer is told to nobody else.
    pub(super) fn ask_number(
        choices: &mut ChoiceContext<'_>,
        (p, source): (PlayerId, ObjectId),
        offered: &[u32],
        hidden: bool,
    ) -> Result<u32, Interrupt> {
        let words: Vec<String> = offered.iter().map(u32::to_string).collect();
        let first = words.first().ok_or_else(invalid)?.clone();
        let default = ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(first),
        };
        let answer = choices.ask(PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser: p,
            choice_type: default.choice_type(),
            reason: ChoiceReason {
                cr: "CR 608.2d".into(),
                source: Some(source),
            },
            min: 1,
            max: 1,
            hidden,
            reveal_to: if hidden { vec![p] } else { vec![] },
            default_on_timeout: default,
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseOptionOrValue {
                option_type: "NUMBER".into(),
                allowed: AllowedValues::Texts(words),
            },
        })?;
        match answer {
            ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Text(t),
            } => t.parse().map_err(|_| invalid()),
            _ => Err(failure("expected a number".into())),
        }
    }

    /// One of the opponents of `p`, whom `p` picks.
    pub(super) fn pick_opponent(
        &self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
    ) -> Result<Option<PlayerId>, Interrupt> {
        let mut all = InterpEnv::players(self);
        all.retain(|&other| InterpEnv::opponents(self, p, other));
        if all.len() < 2 {
            return Ok(all.first().copied());
        }
        let words = all.iter().map(|o| format!("Player {}", o.get())).collect();
        let chosen = text(choices, p, source, "ANCHOR_WORD", words)?;
        Ok(all
            .into_iter()
            .find(|o| format!("Player {}", o.get()) == chosen))
    }

    // CR 608.2d. The number stays secret until the guess is made. The numbers that were chosen
    // before are kept by the permanent, and a new object has none (CR 400.7).
    fn guess_number(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        guess: &Guess,
    ) -> Result<(), Interrupt> {
        if !guess.sound() {
            return Err(invalid());
        }
        let source = ctx.source.ok_or_else(invalid)?;
        let Guess { store, min, max } = guess;
        let used = |n: u32| format!("{store}.used.{n}");
        let left: Vec<u32> = (*min..=*max)
            .filter(|n| {
                let memory = self.memories.get(source);
                memory.is_none_or(|m| m.choice(&used(*n)).is_none())
            })
            .collect();
        let set = |w: &mut World, key: &str, n: i64| {
            let memory = w.memories.get_mut_or_default(source);
            memory.set_choice(&format!("{store}.{key}"), Stored::Number(n));
        };
        for key in ["made", "right", "guessed"] {
            set(self, key, 0);
        }
        let you = ctx.controller;
        let guesser = self.pick_opponent(choices, you, source)?;
        let (false, Some(guesser)) = (left.is_empty(), guesser) else {
            return Ok(());
        };
        // Read later like the high bidder: `{"ref":"REMEMBERED","key":"chosenPlayer"}`.
        self.memories
            .get_mut_or_default(source)
            .set_choice("chosenPlayer", Stored::Player(guesser));
        let secret = Self::ask_number(choices, (you, source), &left, true)?;
        // Which numbers are left is known to everyone, and any number can be guessed.
        let every: Vec<u32> = (*min..=*max).collect();
        let guessed = Self::ask_number(choices, (guesser, source), &every, false)?;
        for (player, n) in [(guesser, guessed), (you, secret)] {
            self.publish(Domain::VoteCast {
                player,
                target: None,
                label: Some(n.to_string()),
                known_to: None,
            });
        }
        self.memories
            .get_mut_or_default(source)
            .set_choice(&used(secret), Stored::Number(1));
        set(self, "made", 1);
        set(self, "right", i64::from(secret == guessed));
        set(self, "guessed", i64::from(guessed));
        Ok(())
    }

    // R3. Chance picks the offers one after another, each among those that are left.
    fn take_offer(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        offer: Offer,
    ) -> Result<(), Interrupt> {
        if !offer.sound() {
            return Err(invalid());
        }
        let source = ctx.source.ok_or_else(invalid)?;
        let mut left = offer.modes;
        let mut open = Vec::new();
        for _ in 0..offer.offered {
            let at = effects::EffectHost::random_below(self, left.len() as u64);
            open.push(left.remove(usize::try_from(at).map_err(|_| invalid())?));
        }
        let words = open.iter().map(|m| m.id.clone()).collect();
        let id = text(choices, ctx.controller, source, "ANCHOR_WORD", words)?;
        let mode = (open.into_iter().find(|m| m.id == id)).ok_or_else(invalid)?;
        for step in &mode.effect {
            self.instruction(choices, ctx, step)?;
        }
        Ok(())
    }

    // CR 101.4, 700.3. Everyone separates first. Then, for each of them in turn order, an opponent
    // whom they name chooses a pile.
    fn split_piles(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        piles: &Piles,
    ) -> Result<(), Interrupt> {
        let source = ctx.source.ok_or_else(invalid)?;
        let objects = self.found(ctx, &piles.objects)?;
        let mut separated = Vec::new();
        for player in effects::players_of(self, ctx, &piles.players)? {
            let own: Vec<ObjectId> = (objects.iter().copied())
                .filter(|id| self.live_controller(*id) == Some(player))
                .collect();
            let first = effects::choose_objects(
                self,
                choices,
                ctx,
                ObjectChoice {
                    spec: None,
                    default_chooser: player,
                    candidates: own.clone(),
                    min: 0,
                    max: usize::MAX,
                    cr: "CR 700.3",
                },
            )?;
            let second: Vec<ObjectId> = own.into_iter().filter(|id| !first.contains(id)).collect();
            separated.push((player, first, second));
        }
        let (mut chosen, mut others) = (Vec::new(), Vec::new());
        for (player, mut first, mut second) in separated {
            if first.is_empty() && second.is_empty() {
                continue;
            }
            // Without an opponent nobody chooses, and the piles stay as they are.
            let Some(picker) = self.pick_opponent(choices, player, source)? else {
                continue;
            };
            let label = |n: &str, pile: &[ObjectId]| {
                let ids: Vec<String> = pile.iter().map(|id| id.get().to_string()).collect();
                format!("Pile {n} ({}): {}", pile.len(), ids.join(", "))
            };
            let words = vec![label("1", &first), label("2", &second)];
            let one = words[0].clone();
            if text(choices, picker, source, "PILE", words)? != one {
                std::mem::swap(&mut first, &mut second);
            }
            chosen.append(&mut first);
            others.append(&mut second);
        }
        for (key, pile) in [(&piles.chosen, chosen), (&piles.others, others)] {
            let store = MemoryStore::Memory;
            FlowHost::remember(self, Some(source), key, store, Remembered::Objects(pile))
                .map_err(Interrupt::Error)?;
        }
        Ok(())
    }

    /// Puts `cards` onto the battlefield in one event, each attached to its host.
    fn enter_attached(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        cards: &[(ObjectId, ObjectId)],
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let (mut events, mut fixed, mut moved) = (Vec::new(), BTreeMap::new(), Vec::new());
        for &(object, host) in cards {
            let Some(card) = self.zones.object(object).map(|o| o.card) else {
                continue;
            };
            fixed.insert(card, self.object_host(host));
            moved.push(card);
            events.push(GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Battlefield),
                cause: ZoneChangeCause::Other,
            });
        }
        if events.is_empty() {
            return Ok(vec![]);
        }
        let before = self.clone();
        self.assemble_entry(&before, |w| {
            w.work_scope(|w| w.emit_fixed_batch(choices, EventBatch::from_events(events), &fixed))
                .map(|_| ())
        })?;
        Ok(moved
            .into_iter()
            .filter_map(|card| self.zones.object_of_card(card))
            .filter(|id| self.permanents.get(*id).is_some())
            .collect())
    }

    // CR 303.4f, 303.4g. The controller of the effect names a host for each Aura before any of
    // them enters. One that can't enchant any of the hosts stays where it is.
    fn return_auras(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        auras: &ReturnAuras,
    ) -> Result<(), Interrupt> {
        let hosts = self.found(ctx, &auras.hosts)?;
        let mut cards = self.found(ctx, &auras.objects)?;
        let fitting = |w: &World, aura: ObjectId| -> Vec<ObjectId> {
            let fits = |host: &ObjectId| w.aura_could_enchant(aura, Referent::Object(*host));
            hosts.iter().copied().filter(fits).collect()
        };
        cards.retain(|&aura| !fitting(self, aura).is_empty());
        let ask = |w: &mut World, choices: &mut ChoiceContext<'_>, candidates, (min, max)| {
            let choice = ObjectChoice {
                spec: None,
                default_chooser: ctx.controller,
                candidates,
                min,
                max,
                cr: "CR 303.4f",
            };
            effects::choose_objects(w, choices, ctx, choice)
        };
        if auras.up_to {
            cards = ask(self, choices, cards, (0, usize::MAX))?;
        }
        let mut attached = Vec::new();
        for aura in cards {
            let candidates = fitting(self, aura);
            if let [host] = ask(self, choices, candidates, (1, 1))?.as_slice() {
                attached.push((aura, *host));
            }
        }
        let entered = self.enter_attached(choices, &attached)?;
        if let Some(key) = &auras.store {
            let all = Remembered::Objects(entered);
            FlowHost::remember(self, ctx.source, key, MemoryStore::Memory, all)
                .map_err(Interrupt::Error)?;
        }
        Ok(())
    }

    // CR 109.4, 110.2a, 701.12b. The spell has a new controller, who also controls the permanent
    // that it becomes. An exchange happens as a whole or not at all.
    fn control_spell(
        &mut self,
        ctx: &EvalContext,
        control: &SpellControl,
    ) -> Result<(), Interrupt> {
        let spells = self.found(ctx, &control.objects)?;
        let holder = |w: &World, id: ObjectId| {
            let mut all = w.play.stack.iter();
            all.find(|e| e.id == id && matches!(e.kind, EntryKind::Spell(_)))
                .map(|e| e.controller)
        };
        let Some(given) = &control.exchange else {
            for id in spells {
                if holder(self, id).is_some_and(|old| old != ctx.controller) {
                    self.give_spell(id, ctx.controller)?;
                }
            }
            return Ok(());
        };
        let given = self.found(ctx, given)?;
        let ([spell], [permanent]) = (spells.as_slice(), given.as_slice()) else {
            return Ok(());
        };
        let (Some(a), Some(b)) = (holder(self, *spell), self.live_controller(*permanent)) else {
            return Ok(());
        };
        if a == b {
            return Ok(());
        }
        self.give_spell(*spell, b)?;
        self.change_control(&[(*permanent, a)], &DurationAST::Permanent, ctx.source)
            .map_err(Interrupt::Error)
    }

    fn give_spell(&mut self, id: ObjectId, to: PlayerId) -> Result<(), Interrupt> {
        self.zones
            .set_controller(id, to)
            .map_err(|e| failure(e.to_string()))?;
        if let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == id) {
            entry.controller = to;
        }
        self.refresh_statics(&[id])
    }

    // CR 607.2a, 610.3. The permanent and its Auras leave together. What brings them back is a pair
    // of delayed triggers that know the new objects in exile.
    fn exile_noted(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        exile: &ExileNoted,
    ) -> Result<(), Interrupt> {
        let found = self.found(ctx, &exile.objects)?;
        let [host] = found.as_slice() else {
            return Ok(());
        };
        if self.permanents.get(*host).is_none() {
            return Ok(());
        }
        let counters: BTreeMap<String, i64> = TokenHost::object_counters(self, *host)
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .collect();
        let mut leaving = vec![*host];
        leaving.extend(
            StateHost::attachments_of(self, *host)
                .into_iter()
                .filter(|id| {
                    InterpEnv::object(self, *id)
                        .is_some_and(|v| v.characteristics.subtypes.contains("Aura"))
                }),
        );
        let cards: Vec<Option<CardId>> = leaving
            .iter()
            .map(|id| self.zones.object(*id).map(|o| o.card))
            .collect();
        let events = leaving
            .into_iter()
            .map(|object| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Exile),
                cause: ZoneChangeCause::Exile,
            })
            .collect();
        effects::EffectHost::emit(self, choices, EventBatch::from_events(events))?;
        let exiled = |w: &World, card: &Option<CardId>| {
            let id = w.zones.object_of_card((*card)?)?;
            (w.zones.object(id)?.zone == ZoneId::Exile).then_some(Referent::Object(id))
        };
        let Some(main) = cards.first().and_then(|card| exiled(self, card)) else {
            return Ok(());
        };
        let rest: Vec<Referent> = (cards[1..].iter())
            .filter_map(|card| exiled(self, card))
            .collect();
        let bound = |name: &str| json!({"ref":"BOUND","var":name});
        let mut params = json!({"objects":bound("$noted"),"counters":counters});
        // CR 603.7c. A delayed trigger knows only what it captures.
        let mut captures = json!({"$noted":bound("$noted")});
        let mut own = ctx.clone();
        own.bindings.insert("$noted".into(), vec![main]);
        if !rest.is_empty() {
            params["attached"] = bound("$notedAuras");
            captures["$notedAuras"] = bound("$notedAuras");
            own.bindings.insert("$notedAuras".into(), rest);
        }
        // CR 603.7c. The source may have left or become untapped before this ability resolved.
        for kind in ["LEAVES_BATTLEFIELD", "UNTAPPED"] {
            let step = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                "captures":captures,
                "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"}}},
                "effect":[{"op":"NATIVE_EFFECT","id":"native.zone.return_noted","version":1,
                    "params":params}]});
            let step = serde_json::from_value(step).map_err(broken)?;
            self.instruction(choices, &own, &step)?;
        }
        Ok(())
    }

    // CR 610.3c. "If you do": the Auras come back only if the permanent did.
    fn return_noted(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        noted: &ReturnNoted,
    ) -> Result<(), Interrupt> {
        let in_exile = |w: &World, id: &ObjectId| {
            (w.zones.object(*id)).is_some_and(|o| o.zone == ZoneId::Exile)
        };
        let mut main = self.found(ctx, &noted.objects)?;
        main.retain(|id| in_exile(self, id));
        let [main] = main.as_slice() else {
            return Ok(());
        };
        let card = self.zones.object(*main).ok_or_else(invalid)?.card;
        let counters: Map<String, Value> = (noted.counters.iter())
            .map(|(kind, n)| (kind.clone(), json!({"LITERAL":n})))
            .collect();
        let mut step = json!({"op":"MOVE","toZone":"BATTLEFIELD","tapped":true,
            "objects":{"ref":"BOUND","var":"$returning"}});
        if !counters.is_empty() {
            step["entryCounters"] = Value::Object(counters);
        }
        let step = serde_json::from_value(step).map_err(broken)?;
        let mut own = ctx.clone();
        own.bindings
            .insert("$returning".into(), vec![Referent::Object(*main)]);
        self.instruction(choices, &own, &step)?;
        let host =
            (self.zones.object_of_card(card)).filter(|id| self.permanents.get(*id).is_some());
        let Some(host) = host else {
            return Ok(());
        };
        let Some(attached) = &noted.attached else {
            return Ok(());
        };
        let mut auras = self.found(ctx, attached)?;
        auras.retain(|id| in_exile(self, id));
        auras.retain(|&id| self.aura_could_enchant(id, Referent::Object(host)));
        let all: Vec<_> = auras.into_iter().map(|id| (id, host)).collect();
        self.enter_attached(choices, &all).map(|_| ())
    }
}
