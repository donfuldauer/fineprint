// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native effects that ask several players or treat several objects as one step: searches whose
//! finds are split between two players, names guessed for the top cards, copies for each other
//! opponent, piles for blockers, noted types and exchanged text boxes (REQ-DSL-010).
use super::replacement::text;
use super::shared_natives::{Params, invalid, only, read, read_opt};
use super::*;
use crate::casting::{CopyRequest, CopyState, NewTargets, copy_spell_or_ability};
use crate::choice::ChoiceTarget;
use crate::effects::{self, EffectHost, ObjectChoice, TokenHost};
use crate::events::{CounterTarget, EventBatch};
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::layers::LayerModification;
use crate::memory::ChoiceValue as Stored;
use fineprint_dsl::ability::Layer;
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The native effects of this module.
pub(super) const TABLE_NATIVES: [&str; 8] = [
    "native.choice.note_type",
    "native.combat.block_piles",
    "native.copy.each_other_opponent",
    "native.counters.remove_all",
    "native.library.name_top",
    "native.library.search_split",
    "native.play.open_zone",
    "native.text.exchange",
];

/// The start of the Memory key that says that a creature type was noted.
const NOTED: &str = "noted.";

fn step(raw: Value) -> Result<Instruction, Interrupt> {
    serde_json::from_value(raw).map_err(|_| invalid())
}

fn bind(ctx: &EvalContext, bound: &[(&str, Vec<Referent>)]) -> EvalContext {
    let mut own = ctx.clone();
    for (name, items) in bound {
        own.bindings.insert((*name).to_owned(), items.clone());
    }
    own
}

/// A key of the Memory that an ability names.
fn stored_key(params: &Params) -> Result<Option<String>, Interrupt> {
    let store: Option<String> = read_opt(params, "store")?;
    if store
        .as_ref()
        .is_some_and(|key| key.trim().is_empty() || key.contains(['$', '.']))
    {
        return Err(invalid());
    }
    Ok(store)
}

impl World {
    /// Carries out the native effect `id` of this module.
    pub(super) fn run_table_native(
        &mut self,
        id: &str,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        match id {
            "native.choice.note_type" => self.note_type(choices, ctx, params),
            "native.combat.block_piles" => self.block_piles(choices, ctx, params),
            "native.copy.each_other_opponent" => self.copy_for_others(choices, ctx, params),
            "native.counters.remove_all" => self.remove_all_counters(choices, ctx, params),
            "native.library.name_top" => self.name_top(choices, ctx, params),
            "native.library.search_split" => self.search_split(choices, ctx, params),
            "native.play.open_zone" => self.open_zone(ctx, params),
            "native.text.exchange" => self.exchange_text(ctx, params),
            _ => Err(invalid()),
        }
    }

    // CR 607.2d. The type is kept like one chosen as the permanent entered, and it isn't offered to
    // this permanent again.
    fn note_type(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &[])?;
        let Some(source) = ctx.source.filter(|id| self.permanents.get(*id).is_some()) else {
            return Ok(());
        };
        let vocab = RulesVocabulary::bundled().map_err(|_| invalid())?;
        let mut types: Vec<String> = vocab
            .subtype_groups
            .iter()
            .filter(|g| g.card_types.iter().any(|t| t == "Creature"))
            .flat_map(|g| g.subtypes.iter().cloned())
            .collect();
        types.sort_unstable();
        types.dedup();
        let noted = |name: &String| {
            self.memories
                .get(source)
                .is_some_and(|m| m.choice(&format!("{NOTED}{name}")).is_some())
        };
        types.retain(|name| !noted(name));
        if types.is_empty() {
            return Ok(());
        }
        let name = text(choices, ctx.controller, source, "CREATURE_TYPE", types)?;
        let memory = self.memories.get_mut_or_default(source);
        memory.set_choice(&format!("{NOTED}{name}"), Stored::Number(1));
        memory.set_choice("chosenType", Stored::CreatureType(name));
        self.refresh_statics(&[source])
    }

    // CR 509.1b, 608.2d, 611.2c. Each defending player divides the blockers in two piles, then each
    // attacker is given one of them. The members of the piles stay fixed; who may block in spite of
    // them is asked as blockers are declared.
    fn block_piles(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["attackers", "divided", "alsoBlockedBy"])?;
        let divided: PredicateAST = read(params, "divided")?;
        let also: Option<PredicateAST> = read_opt(params, "alsoBlockedBy")?;
        let attackers = self.native_objects(ctx, params, "attackers")?;
        let mut defenders: Vec<PlayerId> = Vec::new();
        for id in &attackers {
            defenders.extend(InterpEnv::defending_player(self, *id));
        }
        let here = InterpEnv::players(self);
        let seats: Vec<PlayerId> = here.into_iter().filter(|p| defenders.contains(p)).collect();
        let mut piles: [Vec<Referent>; 2] = [vec![], vec![]];
        for player in seats {
            let mut own = Vec::new();
            for id in self.permanents.ids() {
                if self.live_controller(id) == Some(player)
                    && let Some(view) = InterpEnv::object(self, id)
                    && interp::eval_predicate_object(self, ctx, &divided, &view)
                        .map_err(|_| invalid())?
                {
                    own.push(id);
                }
            }
            let left = effects::choose_objects(
                self,
                choices,
                ctx,
                ObjectChoice {
                    spec: None,
                    default_chooser: player,
                    candidates: own.clone(),
                    min: 0,
                    max: own.len(),
                    cr: "CR 608.2d",
                },
            )?;
            for id in own {
                piles[usize::from(!left.contains(&id))].push(Referent::Object(id));
            }
        }
        let source = ctx.source.ok_or_else(invalid)?;
        for attacker in attackers {
            let sides = vec!["LEFT".to_owned(), "RIGHT".to_owned()];
            let side = text(choices, ctx.controller, source, "ANCHOR_WORD", sides)?;
            let own = bind(
                ctx,
                &[
                    ("$attacker", vec![Referent::Object(attacker)]),
                    ("$pile", piles[usize::from(side == "RIGHT")].clone()),
                ],
            );
            let mut allowed = vec![json!({"pred":"SAME_AS","ref":"BOUND","var":"$pile"})];
            if let Some(also) = &also {
                allowed.push(serde_json::to_value(also).map_err(|_| invalid())?);
            }
            let rule = step(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"UNTIL_END_OF_COMBAT"},"effects":[{"type":"RULE",
                "kind":"EVASION","attackers":{"ref":"BOUND","var":"$attacker"},
                "blockedOnlyBy":{"zones":["BATTLEFIELD"],"op":"OR","conditions":allowed}}]}))?;
            self.instruction(choices, &own, &rule)?;
        }
        Ok(())
    }

    // CR 707.10e. For each opponent but the one behind the only target, a copy with that player or
    // one of that player's permanents as its target. Without a legal one there is no copy.
    fn copy_for_others(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects"])?;
        let source = ctx.source.ok_or_else(invalid)?;
        for id in self.native_objects(ctx, params, "objects")? {
            let mut targets: Vec<ChoiceTarget> = self
                .copy_entry(id)
                .into_iter()
                .flat_map(|e| e.targets.iter().map(|t| t.target))
                .collect();
            targets.sort();
            targets.dedup();
            let &[only_target] = targets.as_slice() else {
                continue;
            };
            let behind = match only_target {
                ChoiceTarget::Player(p) => Some(p),
                ChoiceTarget::Object(o) => self
                    .live_controller(o)
                    .or_else(|| InterpEnv::lki(self, o).and_then(|v| v.controller)),
            };
            let others = effects::players_of(
                self,
                ctx,
                &PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
            )?;
            let mut copied = false;
            for player in others.into_iter().filter(|p| Some(*p) != behind) {
                let mut legal: Option<Vec<ChoiceTarget>> = None;
                for slot in CopyState::target_slots(self, id, ctx.controller) {
                    legal = Some(match legal {
                        None => slot.candidates,
                        Some(old) => old
                            .into_iter()
                            .filter(|t| slot.candidates.contains(t))
                            .collect(),
                    });
                }
                let legal = legal.unwrap_or_default();
                let themself = legal.contains(&ChoiceTarget::Player(player));
                let theirs: Vec<ObjectId> = legal
                    .iter()
                    .filter_map(|t| match t {
                        ChoiceTarget::Object(o) if self.permanents.get(*o).is_some() => Some(*o),
                        _ => None,
                    })
                    .filter(|o| self.live_controller(*o) == Some(player))
                    .collect();
                let permanent = match (themself, theirs.is_empty()) {
                    (false, true) => continue,
                    (true, true) => false,
                    (false, false) => true,
                    (true, false) => {
                        let kinds = vec!["PLAYER".to_owned(), "PERMANENT".to_owned()];
                        text(choices, ctx.controller, source, "ANCHOR_WORD", kinds)? == "PERMANENT"
                    }
                };
                let target = if permanent {
                    let chosen = effects::choose_objects(
                        self,
                        choices,
                        ctx,
                        ObjectChoice {
                            spec: None,
                            default_chooser: ctx.controller,
                            candidates: theirs,
                            min: 1,
                            max: 1,
                            cr: "CR 608.2d",
                        },
                    )?;
                    let Some(one) = chosen.first() else {
                        continue;
                    };
                    ChoiceTarget::Object(*one)
                } else {
                    ChoiceTarget::Player(player)
                };
                self.reserve_objects(1)?;
                let request = CopyRequest {
                    original: id,
                    copier: ctx.controller,
                    new_targets: NewTargets::Specified(target),
                };
                copy_spell_or_ability(self, choices, &request)?;
                copied = true;
            }
            if copied {
                self.copy_once_more(choices, ctx.controller, id)?;
            }
            self.check_action()?;
        }
        Ok(())
    }

    // CR 122.1, 122.6. All counters of all kinds leave at once. What was removed is counted for a
    // later instruction.
    fn remove_all_counters(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["from", "store"])?;
        let from: ReferenceAST = read(params, "from")?;
        let store = stored_key(params)?;
        let mut from = interp::resolve_reference(self, ctx, &from)
            .map_err(|_| invalid())?
            .items;
        from.sort_unstable();
        from.dedup();
        let (mut events, mut removed) = (Vec::new(), 0_i64);
        for item in &from {
            let (target, counters): (_, BTreeMap<String, i64>) = match item {
                Referent::Object(id) => {
                    let counters = TokenHost::object_counters(self, *id);
                    (CounterTarget::Object(*id), counters)
                }
                Referent::Player(p) => {
                    let counters = TokenHost::player_counters(self, *p);
                    (CounterTarget::Player(*p), counters)
                }
            };
            for (kind, amount) in counters.into_iter().filter(|(_, n)| *n > 0) {
                removed = removed.saturating_add(amount);
                events.push(GameEvent::RemoveCounters {
                    target,
                    kind,
                    amount,
                });
            }
        }
        if !events.is_empty() {
            self.emit(choices, EventBatch::from_events(events))?;
        }
        if let (Some(store), Some(source)) = (store, ctx.source) {
            self.memories
                .get_mut_or_default(source)
                .set_choice(&store, Stored::Number(removed));
        }
        Ok(())
    }

    // CR 101.4, 201.4, 701.20a. Everybody names a card before the first card is shown.
    fn name_top(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players"])?;
        let names: fineprint_dsl::choice::ChoiceSpec =
            serde_json::from_value(json!({"chooser":{"ref":"CONTROLLER"},"kind":"CARD_NAME"}))
                .map_err(|_| invalid())?;
        let mut named = Vec::new();
        for player in self.native_players(ctx, params)? {
            let name = effects::choose_word(self, choices, ctx, &names, player)?;
            named.push((player, name));
        }
        let mut shown = Vec::new();
        for (player, name) in named {
            if let Some(top) = self
                .zones
                .contents(ZoneId::Library(player))
                .first()
                .copied()
            {
                self.show_action_object(top)?;
                shown.push((top, name));
            }
        }
        let (mut right, mut wrong) = (Vec::new(), Vec::new());
        for (card, name) in shown {
            let fits = InterpEnv::object(self, card)
                .is_some_and(|view| view.characteristics.names.contains(&name));
            let pile = if fits { &mut right } else { &mut wrong };
            pile.push(Referent::Object(card));
        }
        for (cards, to) in [
            (right, json!({"toZone":"HAND"})),
            (wrong, json!({"toZone":"LIBRARY","position":"BOTTOM"})),
        ] {
            if cards.is_empty() {
                continue;
            }
            let own = bind(ctx, &[("$named", cards)]);
            let mut raw = json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$named"}});
            if let (Some(raw), Value::Object(to)) = (raw.as_object_mut(), to) {
                raw.extend(to);
            }
            self.instruction(choices, &own, &step(raw)?)?;
        }
        Ok(())
    }

    // CR 101.4, 608.2e, 701.23a. The players say in turn order whether they search. All cards that
    // they find enter together, and then those who searched shuffle.
    fn search_split(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "selector", "count"])?;
        let selector: ObjectSelectorAST = read(params, "selector")?;
        let count: ValueExpressionAST = read(params, "count")?;
        let mut searchers = Vec::new();
        for player in self.native_players(ctx, params)? {
            if effects::ask_yes_no(choices, ctx, player, "CR 608.2d")? {
                searchers.push(Referent::Player(player));
            }
        }
        if searchers.is_empty() {
            return Ok(());
        }
        let own = bind(ctx, &[("$searchers", searchers)]);
        let who = json!({"ref":"BOUND","var":"$searchers"});
        let search = step(
            json!({"op":"SEARCH_LIBRARY","player":who,"selector":selector,
            "count":count,"toZone":"BATTLEFIELD","remainderZone":"BATTLEFIELD",
            "underControlOf":{"ref":"CONTROLLER"},"tapped":true,"remainderTapped":true}),
        )?;
        self.instruction(choices, &own, &search)?;
        self.instruction(choices, &own, &step(json!({"op":"SHUFFLE","player":who}))?)
    }

    // CR 612.1, 613.1c. Each of the two objects has the text box that the other one has now, with
    // the changes that effects have made to its text.
    fn exchange_text(&mut self, ctx: &EvalContext, params: &Params) -> Result<(), Interrupt> {
        only(params, &["objects", "duration"])?;
        let duration: DurationAST = read(params, "duration")?;
        let mut objects = self.native_objects(ctx, params, "objects")?;
        objects.retain(|id| self.permanents.get(*id).is_some());
        objects.sort_unstable();
        objects.dedup();
        // CR 701.12a. Without both there is no exchange.
        let &[first, second] = objects.as_slice() else {
            return Ok(());
        };
        let (one, other) = (self.text_box(first)?.0, self.text_box(second)?.0);
        self.affect(ctx, &[first], Layer::L3, other, &duration)?;
        self.affect(ctx, &[second], Layer::L3, one, &duration)?;
        self.refresh_statics(&[first, second])
    }

    /// The text box of the permanent `id` as layer 3 leaves it, and the abilities in it.
    pub(super) fn text_box(
        &self,
        id: ObjectId,
    ) -> Result<(LayerModification, Vec<fineprint_dsl::ability::AbilityAST>), Interrupt> {
        let board = Board::of(self);
        let env = crate::state::GameEnvironment::new(&self.game, &board);
        let live = crate::layers::copiable_values(self.game.effects(), &env, id)
            .map_err(|e| failure(e.to_string()))?
            .characteristics;
        let live = crate::layers::statics::reworded(&self.game, id, &live).unwrap_or(live);
        let text = LayerModification::SetTextBox {
            rules_text: live.rules_text,
            abilities: live.abilities.clone(),
        };
        Ok((text, live.abilities))
    }
}
