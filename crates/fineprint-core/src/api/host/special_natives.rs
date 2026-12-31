// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Native effects on spells and abilities that are on the stack, and procedures of several steps
//! that no single instruction carries out (REQ-DSL-010, REQ-DSL-012, REQ-CAST-003).
use super::replacement::text;
use super::shared_natives::{BASIC_LAND_TYPES, Params, invalid, only, read, read_opt};
use super::*;
use crate::casting::{ChangeMode, ChangeRequest, CopyState, change_targets_among};
use crate::choice::{ChoiceTarget, TargetSlot};
use crate::effects::{self, ContinuousHost, EffectHost, ObjectChoice, Prohibited, StateHost};
use crate::events::{DamageTarget, Outcome};
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::resolve::EntryKind;
use fineprint_dsl::ability::{AbilityAST, Layer};
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST, PredicateAST};
use std::collections::BTreeSet;

/// What `native.choice.word` chooses instead of a subtype.
const CARD_NAME: &str = "CARD_NAME";

/// `value` with `word` in every place where the text `var` stands.
fn put_word(value: &mut serde_json::Value, var: &str, word: &str) {
    match value {
        serde_json::Value::String(s) if s == var => word.clone_into(s),
        serde_json::Value::Array(items) => {
            items.iter_mut().for_each(|v| put_word(v, var, word));
        }
        serde_json::Value::Object(members) => {
            members.values_mut().for_each(|v| put_word(v, var, word));
        }
        _ => {}
    }
}

/// How many of `wanted` can each have an object of their own that is not in `used`.
fn most_pairs(wanted: &[Vec<ObjectId>], used: &BTreeSet<ObjectId>) -> usize {
    fn place(
        at: usize,
        wanted: &[Vec<ObjectId>],
        tried: &mut BTreeSet<ObjectId>,
        held: &mut std::collections::BTreeMap<ObjectId, usize>,
    ) -> bool {
        for &id in &wanted[at] {
            if !tried.insert(id) {
                continue;
            }
            let free = match held.get(&id).copied() {
                None => true,
                Some(other) => place(other, wanted, tried, held),
            };
            if free {
                held.insert(id, at);
                return true;
            }
        }
        false
    }
    let mut held = std::collections::BTreeMap::new();
    (0..wanted.len())
        .filter(|&at| place(at, wanted, &mut used.clone(), &mut held))
        .count()
}

/// The name of a player variable: a `$` and a word.
fn variable(params: &Params) -> Result<String, Interrupt> {
    let var: String = read(params, "var")?;
    if var.len() < 2 || !var.starts_with('$') || var.contains('.') {
        return Err(invalid());
    }
    Ok(var)
}

impl World {
    /// Carries out the native effect `id` of this module.
    pub(super) fn run_special_native(
        &mut self,
        id: &str,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        match id {
            "native.spell.gain_control" => self.gain_spells(choices, ctx, params),
            "native.spell.exchange_control" => self.exchange_with_spell(choices, ctx, params),
            "native.spell.random_targets" => self.reselect_at_random(choices, ctx, params),
            "native.spell.give_ability" => self.ability_for_spells(ctx, params),
            "native.spell.to_library_instead" => self.send_spells_to_library(ctx, params),
            // CR 101.2. `copy_banned` reads it from the instructions of the ability on the stack.
            // CR 608.2b. `resolve_instant_or_ability` reads the other one there.
            "native.ability.uncopyable" | "native.ability.resolves_anyway" => only(params, &[]),
            "native.ability.share" => self.share_abilities(ctx, params),
            "native.zone.chosen_pile" => self.sacrifice_chosen_pile(choices, ctx, params),
            "native.action.sacrifice_each" => self.sacrifice_one_of_each(choices, ctx, params),
            "native.choice.word" => self.choose_subtype_for(choices, ctx, params),
            "native.damage.last_source" => self.last_damage_dealer(choices, ctx, params),
            "native.choice.cast_spell" => self.choose_cast_spell(choices, ctx, params),
            "native.combat.destroy_blocked" => self.destroy_blocked(choices, ctx, params),
            "native.trigger.unless_paid" => self.delay_unless_paid(choices, ctx, params),
            _ => Err(invalid()),
        }
    }

    /// CR 110.2, 608.2c. `player` controls the spell or ability `id` from now on, also as the
    /// permanent that it becomes.
    fn take_from_stack(&mut self, id: ObjectId, player: PlayerId) -> Result<bool, Interrupt> {
        let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == id) else {
            return Ok(false);
        };
        if entry.controller == player {
            return Ok(false);
        }
        entry.controller = player;
        if let EntryKind::Triggered(t) = &mut entry.kind {
            t.controller = player;
        }
        if self.zones.object(id).is_some() {
            self.zones
                .set_controller(id, player)
                .map_err(|e| failure(e.to_string()))?;
        }
        self.refresh_rules()?;
        Ok(true)
    }

    // CR 115.7d. The player can leave any of the targets as they are.
    fn offer_new_targets(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        chooser: PlayerId,
    ) -> Result<(), Interrupt> {
        let request = ChangeRequest {
            object: id,
            chooser,
            mode: ChangeMode::Any,
        };
        change_targets_among(self, choices, &request, false, &|_, _| true)?;
        self.check_action()
    }

    fn gain_spells(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects", "newTargets"])?;
        let new: Option<bool> = read_opt(params, "newTargets")?;
        let selector: ObjectSelectorAST = read(params, "objects")?;
        for id in self.stack_entries_of(ctx, &selector)? {
            self.take_from_stack(id, ctx.controller)?;
            if new == Some(true) {
                self.offer_new_targets(choices, id, ctx.controller)?;
            }
        }
        Ok(())
    }

    // CR 701.12b. Either both change hands or neither does.
    fn exchange_with_spell(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["spell", "permanent", "newTargets"])?;
        let new: Option<bool> = read_opt(params, "newTargets")?;
        let selector: ObjectSelectorAST = read(params, "spell")?;
        let spells = self.stack_entries_of(ctx, &selector)?;
        let permanents = self.native_objects(ctx, params, "permanent")?;
        let holder = |w: &World, id: ObjectId| {
            let entry = w.play.stack.iter().find(|e| e.id == id);
            entry.map(|e| e.controller)
        };
        let &[spell] = spells.as_slice() else {
            return Ok(());
        };
        if let &[permanent] = permanents.as_slice()
            && let Some(first) = holder(self, spell)
            && let Some(second) = self.live_controller(permanent)
            && first != second
        {
            self.change_control(&[(permanent, first)], &DurationAST::Permanent, ctx.source)
                .map_err(Interrupt::Error)?;
            // An effect can say that the permanent doesn't change its controller.
            if self.live_controller(permanent) == Some(first) {
                self.take_from_stack(spell, second)?;
            }
        }
        if new == Some(true)
            && let Some(player) = holder(self, spell)
        {
            self.offer_new_targets(choices, spell, player)?;
        }
        Ok(())
    }

    // CR 115.1, 115.7d. Chance picks each target among all legal ones, the one it has now among
    // them. A target without a legal choice stays.
    fn reselect_at_random(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects", "avoid", "withCopy"])?;
        let selector: ObjectSelectorAST = read(params, "objects")?;
        let avoid: Option<PlayerSelectorAST> = read_opt(params, "avoid")?;
        let avoid = match avoid {
            Some(who) => effects::players_of(self, ctx, &who)?,
            None => vec![],
        };
        let copy: Option<bool> = read_opt(params, "withCopy")?;
        let mut ids = self.stack_entries_of(ctx, &selector)?;
        if copy == Some(true) {
            for original in ids.clone() {
                let request = crate::casting::CopyRequest {
                    original,
                    copier: ctx.controller,
                    new_targets: crate::casting::NewTargets::Keep,
                };
                let made = crate::casting::copy_spell_or_ability(self, choices, &request)?;
                if let crate::casting::CopyOutcome::Copied { copy, .. } = made {
                    ids.push(copy);
                    self.copy_once_more(choices, ctx.controller, original)?;
                }
            }
        }
        for id in ids {
            let Some(object) = self.stack_object(id) else {
                continue;
            };
            let mut targets = object.proposal.targets.clone();
            let specs = CopyState::target_slots(self, id, object.controller);
            let mut by_chance = false;
            for (spec, current) in specs.into_iter().zip(&mut targets) {
                // A target that depends on another one can't be drawn by itself.
                let joint = spec.constraint.is_some() || !spec.groups.is_empty();
                if current.is_empty() || spec.previous.is_some() || joint && current.len() > 1 {
                    continue;
                }
                let n = current.len();
                let slot = TargetSlot {
                    distinct_groups: spec.distinct_groups,
                    constraint: spec.constraint,
                    previous: None,
                    groups: spec.groups,
                    min: n as u64,
                    max: n as u64,
                    legal: spec.candidates,
                    current: vec![],
                }
                .constrain();
                let mut legal = slot.legal;
                legal.retain(|t| match *t {
                    ChoiceTarget::Player(p) => !avoid.contains(&p),
                    ChoiceTarget::Object(o) => {
                        self.live_controller(o).is_none_or(|p| !avoid.contains(&p))
                    }
                });
                legal.sort_unstable();
                legal.dedup();
                if legal.len() < n {
                    continue;
                }
                let mut drawn = Vec::with_capacity(n);
                for _ in 0..n {
                    let at = usize::try_from(self.random_below(legal.len() as u64));
                    drawn.push(legal.remove(at.map_err(|_| invalid())?));
                }
                drawn.sort_unstable();
                *current = drawn;
                by_chance = true;
            }
            if targets != object.proposal.targets {
                self.retarget(id, &targets);
                self.check_action()?;
            }
            if by_chance {
                let kind = fineprint_dsl::ability::EventKind::ChanceDecided;
                effects::EffectHost::note_deeds(self, kind, &[(ctx.controller, None)])?;
            }
        }
        Ok(())
    }

    // CR 400.7. What a permanent spell gained, the permanent has too.
    fn ability_for_spells(&mut self, ctx: &EvalContext, params: &Params) -> Result<(), Interrupt> {
        only(params, &["objects", "ability"])?;
        let ability: AbilityAST = read(params, "ability")?;
        let selector: ObjectSelectorAST = read(params, "objects")?;
        let source = ctx.source.ok_or_else(invalid)?;
        for id in self.stack_entries_of(ctx, &selector)? {
            if self.zones.object(id).is_some() {
                self.give_spell_ability(ctx.controller, source, id, ability.clone())?;
            }
        }
        Ok(())
    }

    // CR 614.1a. A spell that would be put into a graveyard goes to the bottom of its owner's
    // library instead, however it leaves the stack.
    fn send_spells_to_library(
        &mut self,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["objects"])?;
        let selector: ObjectSelectorAST = read(params, "objects")?;
        for id in self.stack_entries_of(ctx, &selector)? {
            if self.zones.object(id).is_some() {
                self.play.stack_grave_library.insert(id);
            }
        }
        Ok(())
    }

    // CR 608.2h, 611.2c. Every ability with one of these keywords, each kind of it once, is given
    // to all of the objects.
    fn share_abilities(&mut self, ctx: &EvalContext, params: &Params) -> Result<(), Interrupt> {
        only(params, &["from", "to", "keywords", "duration"])?;
        let duration: DurationAST = read(params, "duration")?;
        let keywords: Vec<String> = read(params, "keywords")?;
        if keywords.is_empty()
            || !(keywords.iter()).all(|k| crate::keywords::ALL_KEYWORDS.get(k).is_some())
        {
            return Err(invalid());
        }
        let mut to = self.native_objects(ctx, params, "to")?;
        to.retain(|id| self.permanents.get(*id).is_some());
        let mut given: std::collections::BTreeMap<String, AbilityAST> =
            std::collections::BTreeMap::new();
        for id in self.native_objects(ctx, params, "from")? {
            let view = InterpEnv::object(self, id).or_else(|| self.lki(id));
            for ability in view.into_iter().flat_map(|v| v.characteristics.abilities) {
                if let AbilityAST::Keyword(k) = &ability
                    && keywords.iter().any(|w| k.keyword.eq_ignore_ascii_case(w))
                {
                    let kind = serde_json::json!([k.keyword, k.params]).to_string();
                    given.entry(kind).or_insert(ability);
                }
            }
        }
        if to.is_empty() {
            return Ok(());
        }
        for ability in given.into_values() {
            let change = crate::layers::LayerModification::AddAbility(ability);
            self.affect(ctx, &to, Layer::L6, change, &duration)?;
        }
        self.refresh_statics(&to)
    }

    // CR 101.4, 608.2e, 700.3. Every player makes the piles, then the controller of the effect
    // picks one of each player, and all of them are sacrificed at once.
    fn sacrifice_chosen_pile(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "objects"])?;
        let source = ctx.source.ok_or_else(invalid)?;
        let objects = self.native_objects(ctx, params, "objects")?;
        let mut separated = Vec::new();
        for player in self.native_players(ctx, params)? {
            let mut second: Vec<ObjectId> = (objects.iter().copied())
                .filter(|id| self.live_controller(*id) == Some(player))
                .collect();
            let first = effects::choose_objects(
                self,
                choices,
                ctx,
                ObjectChoice {
                    spec: None,
                    default_chooser: player,
                    candidates: second.clone(),
                    min: 0,
                    max: usize::MAX,
                    cr: "CR 700.3",
                },
            )?;
            second.retain(|id| !first.contains(id));
            if !first.is_empty() || !second.is_empty() {
                separated.push([first, second]);
            }
        }
        let mut gone = Vec::new();
        for [first, second] in separated {
            let label = |n: u8, pile: &[ObjectId]| {
                let names = pile.iter().map(|id| {
                    let view = InterpEnv::object(self, *id);
                    let names = view.into_iter().flat_map(|v| v.characteristics.names);
                    let names: Vec<String> = names.collect();
                    if names.is_empty() {
                        "Unnamed creature".to_owned()
                    } else {
                        names.join(" / ").replace(char::is_control, " ")
                    }
                });
                let names: Vec<String> = names.collect();
                format!("Pile {n} ({}) {}", names.len(), names.join(", "))
                    .trim_end()
                    .to_owned()
            };
            let labels = vec![label(1, &first), label(2, &second)];
            let one = labels[0].clone();
            let picked = text(choices, ctx.controller, source, "ANCHOR_WORD", labels)?;
            gone.extend(if picked == one { first } else { second });
        }
        self.sacrifice_together(choices, gone)
    }

    fn sacrifice_together(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        mut gone: Vec<ObjectId>,
    ) -> Result<(), Interrupt> {
        gone.retain(|id| !self.prohibited(&Prohibited::Sacrifice(*id)));
        let events = gone.into_iter().map(|object| GameEvent::ZoneChange {
            object,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Sacrifice,
        });
        self.emit_all(choices, events.collect())
    }

    // CR 101.4, 608.2e, 609.3, 701.21a. Each player picks a different permanent for each of the
    // descriptions, as many as possible, and then all of them are sacrificed at once.
    fn sacrifice_one_of_each(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["players", "each"])?;
        let each: Vec<PredicateAST> = read(params, "each")?;
        if each.is_empty() {
            return Err(invalid());
        }
        let mut gone = Vec::new();
        for player in self.native_players(ctx, params)? {
            let mut wanted: Vec<Vec<ObjectId>> = vec![vec![]; each.len()];
            for id in self.permanents.ids() {
                if self.live_controller(id) != Some(player)
                    || self.prohibited(&Prohibited::Sacrifice(id))
                {
                    continue;
                }
                let Some(view) = InterpEnv::object(self, id) else {
                    continue;
                };
                for (test, fits) in each.iter().zip(&mut wanted) {
                    if interp::eval_predicate_object(self, ctx, test, &view)
                        .map_err(|_| invalid())?
                    {
                        fits.push(id);
                    }
                }
            }
            let mut used = BTreeSet::new();
            for at in 0..wanted.len() {
                let rest = &wanted[at + 1..];
                let best = most_pairs(&wanted[at..], &used);
                let candidates: Vec<ObjectId> = (wanted[at].iter().copied())
                    .filter(|id| {
                        let mut with = used.clone();
                        with.insert(*id) && most_pairs(rest, &with) + 1 == best
                    })
                    .collect();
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
                used.extend(chosen);
            }
            gone.extend(used);
        }
        self.sacrifice_together(choices, gone)
    }

    // CR 205.3, 608.2d. A subtype of one card type is chosen, and the instructions read it where
    // the variable stands.
    fn choose_subtype_for(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["var", "of", "basic", "body"])?;
        let var = variable(params)?;
        let of: String = read(params, "of")?;
        let basic: Option<bool> = read_opt(params, "basic")?;
        let mut body: Vec<serde_json::Value> = read(params, "body")?;
        let source = ctx.source.ok_or_else(invalid)?;
        if body.is_empty() || of == CARD_NAME && basic.is_some() {
            return Err(invalid());
        }
        // CR 201.4. Any registered name; what follows knows this one, whatever is chosen later.
        if of == CARD_NAME {
            let spec = fineprint_dsl::choice::ChoiceSpec::new(
                PlayerSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Controller),
                fineprint_dsl::choice::ChoiceKind::CardName,
            );
            let name = effects::choose_word(self, choices, ctx, &spec, ctx.controller)?;
            body.iter_mut().for_each(|v| put_word(v, &var, &name));
            return self.run_steps(choices, ctx, body);
        }
        let words: Vec<String> = if basic == Some(true) && of == "Land" {
            BASIC_LAND_TYPES.map(str::to_owned).into()
        } else if basic.is_some() {
            return Err(invalid());
        } else {
            let vocab = RulesVocabulary::bundled().map_err(|_| invalid())?;
            vocab.subtypes_of(&of).map(str::to_owned).collect()
        };
        if words.is_empty() || body.is_empty() {
            return Err(invalid());
        }
        let word = text(choices, ctx.controller, source, "ANCHOR_WORD", words)?;
        body.iter_mut().for_each(|v| put_word(v, &var, &word));
        self.run_steps(choices, ctx, body)
    }

    fn run_steps(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        body: Vec<serde_json::Value>,
    ) -> Result<(), Interrupt> {
        for step in body {
            let step: Instruction = serde_json::from_value(step).map_err(|_| invalid())?;
            self.instruction(choices, ctx, &step)?;
        }
        Ok(())
    }

    // CR 608.2d, 608.2i. A player who cast a matching spell this turn is chosen, and then one of
    // those spells, wherever it is now. The body names both.
    fn choose_cast_spell(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["matches", "var", "caster", "body"])?;
        let var = variable(params)?;
        let caster: String = read(params, "caster")?;
        let matches: PredicateAST = read(params, "matches")?;
        let body: Vec<serde_json::Value> = read(params, "body")?;
        let source = ctx.source.ok_or_else(invalid)?;
        if caster.len() < 2 || !caster.starts_with('$') || caster == var || body.is_empty() {
            return Err(invalid());
        }
        let here = InterpEnv::players(self);
        let mut spells = vec![];
        for (player, view) in &self.play.cast {
            if here.contains(player)
                && interp::eval_predicate_object(self, ctx, &matches, view)
                    .map_err(|_| invalid())?
            {
                let name = view.characteristics.names.iter().next().cloned();
                spells.push((*player, view.id, name.unwrap_or_default()));
            }
        }
        let players: BTreeSet<PlayerId> = spells.iter().map(|s| s.0).collect();
        let called = |p: &PlayerId| format!("Player {}", p.get());
        let Some(mut player) = players.first().copied() else {
            return Ok(());
        };
        if players.len() > 1 {
            let words = players.iter().map(called).collect();
            let word = text(choices, ctx.controller, source, "ANCHOR_WORD", words)?;
            let named = players.iter().find(|p| called(p) == word);
            player = *named.ok_or_else(invalid)?;
        }
        spells.retain(|s| s.0 == player);
        // Spells with one name are told apart by the order in which they were cast.
        let labels: Vec<String> = (spells.iter().enumerate())
            .map(|(i, s)| format!("{}. {}", i + 1, s.2))
            .collect();
        let mut at = 0;
        if labels.len() > 1 {
            let word = text(
                choices,
                ctx.controller,
                source,
                "ANCHOR_WORD",
                labels.clone(),
            )?;
            at = labels.iter().position(|l| *l == word).ok_or_else(invalid)?;
        }
        let mut own = ctx.clone();
        own.bindings.insert(caster, vec![Referent::Player(player)]);
        own.bindings
            .insert(var, vec![Referent::Object(spells[at].1)]);
        self.run_steps(choices, &own, body)
    }

    // CR 119.3, 608.2h. The player who controlled the last matching source that dealt damage to
    // the controller of the effect this turn, as it dealt the damage.
    fn last_damage_dealer(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["matches", "var", "body"])?;
        let var = variable(params)?;
        let matches: PredicateAST = read(params, "matches")?;
        let body: Vec<serde_json::Value> = read(params, "body")?;
        let turn = self.game.turn().turn_number();
        let mut found = None;
        let batches = self.events.log().batches().iter().rev();
        let events = batches
            .take_while(|batch| batch.turn == turn)
            .flat_map(|batch| batch.events.iter().rev());
        for event in events {
            let GameEvent::Damage {
                source: Some(source),
                source_controller,
                target: DamageTarget::Player(hit),
                amount,
                ..
            } = *event.instance.event()
            else {
                continue;
            };
            if hit != ctx.controller || amount <= 0 {
                continue;
            }
            let Some(mut view) = InterpEnv::object(self, source).or_else(|| self.lki(source))
            else {
                continue;
            };
            view.controller = source_controller.or(view.controller);
            let view = self.as_damage_source(view);
            if interp::eval_predicate_object(self, ctx, &matches, &view).map_err(|_| invalid())? {
                found = view.controller;
                break;
            }
        }
        if let Some(player) = found {
            let mut own = ctx.clone();
            own.bindings.insert(var, vec![Referent::Player(player)]);
            self.run_steps(choices, &own, body)?;
        }
        Ok(())
    }

    // CR 509.1g, 608.2i, 701.8. The creatures that `blockers` blocked this turn are destroyed. For
    // each that died, a creature card from the graveyard of the player who controlled it as it was
    // last blocked comes onto the battlefield, all of them together.
    fn destroy_blocked(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["blockers", "noRegeneration", "returnFor"])?;
        let fixed: Option<bool> = read_opt(params, "noRegeneration")?;
        let returned: Option<PredicateAST> = read_opt(params, "returnFor")?;
        let blockers = self.native_objects(ctx, params, "blockers")?;
        let mut last = std::collections::BTreeMap::new();
        for (attacker, blocker) in &self.play.block_pairs {
            if blockers.contains(&blocker.id) {
                last.insert(attacker.id, attacker.controller);
            }
        }
        last.retain(|id, _| {
            let view = InterpEnv::object(self, *id).filter(|_| self.live_controller(*id).is_some());
            view.is_some_and(|v| v.characteristics.card_types.contains("Creature"))
        });
        if last.is_empty() {
            return Ok(());
        }
        let mut own = ctx.clone();
        let doomed = last.keys().map(|id| Referent::Object(*id)).collect();
        own.bindings.insert("$blocked".into(), doomed);
        let mut destroy = serde_json::json!({"op":"DESTROY",
            "objects":{"ref":"BOUND","var":"$blocked"}});
        if fixed == Some(true) {
            destroy["noRegeneration"] = true.into();
        }
        let mark = self.event_mark();
        self.run_steps(choices, &own, vec![destroy])?;
        let Some(returned) = returned else {
            return Ok(());
        };
        let mut owed: Vec<PlayerId> = Vec::new();
        for batch in self.events.log().batches_since(mark) {
            for event in &batch.events {
                if let GameEvent::ZoneChange {
                    cause: ZoneChangeCause::Destroy,
                    ..
                } = event.instance.event()
                    && let Outcome::ZoneChange(m) = &event.outcome
                    && matches!(m.to, ZoneId::Graveyard(_))
                    && let Some(Some(player)) = last.get(&m.old)
                {
                    owed.push(*player);
                }
            }
        }
        let mut chosen: Vec<ObjectId> = Vec::new();
        for player in owed {
            let mut candidates = self.zones.contents(ZoneId::Graveyard(player));
            candidates.retain(|id| {
                !chosen.contains(id)
                    && InterpEnv::object(self, *id).is_some_and(|view| {
                        interp::eval_predicate_object(self, ctx, &returned, &view) == Ok(true)
                    })
            });
            chosen.extend(effects::choose_objects(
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
            )?);
        }
        // Each card comes under its owner's control.
        let mut events = Vec::new();
        for object in chosen {
            let owner = self.zones.object(object).map(|o| o.owner);
            events.push(GameEvent::ZoneChange {
                object,
                request: MoveRequest {
                    controller: owner,
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
                cause: ZoneChangeCause::Other,
            });
        }
        self.emit_all(choices, events)
    }
}
