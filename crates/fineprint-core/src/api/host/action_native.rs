// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live keyword actions. All identities are selected from the resolving context.
use super::*;
use crate::choice::DefinitionError;
use crate::effects::{self, EffectHost, ObjectChoice};
use crate::events::CounterTarget;
use crate::interp::{self, EvalContext, InterpEnv};
use crate::memory::ChoiceValue;
use crate::native::{NativeCall, NativeOutput};
use fineprint_dsl::expr::PlayerSelectorAST;

fn invalid() -> Interrupt {
    broken("invalid keyword action parameter")
}

/// The objects that a resolving GAIN_ACTIVATIONS names one by one, if it does.
fn donors_of(
    c: &fineprint_dsl::ability::CharacteristicEffect,
) -> Option<fineprint_dsl::expr::ObjectSelectorAST> {
    use fineprint_dsl::expr::ObjectSelectorAST as Selector;
    if c.modification.op != "GAIN_ACTIVATIONS" || c.modification.params.len() != 1 {
        return None;
    }
    let cards = c.modification.params.get("cards")?;
    let donors: Selector = serde_json::from_value(cards.clone()).ok()?;
    matches!(donors, Selector::Ref(_)).then_some(donors)
}

/// The turn in which the permanent adapts once as though it had no +1/+1 counters.
const BLIND_ADAPT: &str = "adapt.blind";

impl World {
    /// CR 701.46a. The permanent `source` adapts now. Whether it does as though it had no +1/+1
    /// counters, which an effect allows for one time.
    pub(super) fn takes_blind_adapt(&mut self, source: Option<ObjectId>) -> bool {
        let turn = ChoiceValue::Number(i64::try_from(self.turn_number()).unwrap_or(i64::MAX));
        let Some(id) = source else { return false };
        let marked = (self.memories.get(id)).is_some_and(|m| m.choice(BLIND_ADAPT) == Some(&turn));
        if marked {
            let memory = self.memories.get_mut_or_default(id);
            memory.set_choice(BLIND_ADAPT, ChoiceValue::Number(0));
        }
        marked
    }
}

/// The key by which [`World::kept_choice`] knows the kind of choice of `native.choice.each`.
fn each_key(spec: &fineprint_dsl::choice::ChoiceSpec) -> &'static str {
    if spec.kind == fineprint_dsl::choice::ChoiceKind::Number {
        "chosenNumber"
    } else {
        "chosenWord"
    }
}

/// The players, the choice and the name of its numbers of `native.choice.each`, if they are sound.
fn each_choice(
    params: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Option<(
    Vec<fineprint_dsl::expr::PlayerSelectorAST>,
    fineprint_dsl::choice::ChoiceSpec,
    String,
)> {
    use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
    let mut players = vec![serde_json::from_value(params.get("players")?.clone()).ok()?];
    // "You and target opponent each": the choices of both are revealed together.
    if let Some(more) = params.get("andPlayers") {
        players.push(serde_json::from_value(more.clone()).ok()?);
    }
    let mut spec: ChoiceSpec = serde_json::from_value(params.get("choice")?.clone()).ok()?;
    // CR 101.4. In the open, a later player knows what the earlier ones chose.
    let open = params.get("open");
    if open.is_some_and(|v| *v != true) {
        return None;
    }
    spec.hidden = open.is_none().then_some(true);
    let store = params.get("store")?.as_str()?;
    let word = !store.is_empty() && store.chars().all(|c| c.is_ascii_alphanumeric());
    let sound = params.len() == 2 + players.len() + usize::from(open.is_some())
        && word
        && matches!(spec.kind, ChoiceKind::Number | ChoiceKind::Mode)
        && super::entry_choices::fault(&spec, each_key(&spec)).is_none();
    sound.then(|| (players, spec, store.to_owned()))
}

/// The name of the high bid of `native.choice.bid`, if it is sound, and whether the first bidder
/// starts with a bid of any number.
fn bid_store(
    params: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Option<(String, bool)> {
    let store = params.get("store")?.as_str()?;
    let word = !store.is_empty() && store.chars().all(|c| c.is_ascii_alphanumeric());
    let any = match params.get("start") {
        None => false,
        Some(start) => (start == "ANY").then_some(true)?,
    };
    (params.len() == 1 + usize::from(any) && word).then(|| (store.to_owned(), any))
}

/// REQ-ING-008. Why play can't let each player choose, or bid, as the call says.
pub(super) fn each_choice_fault(
    call: &serde_json::Map<String, serde_json::Value>,
) -> Option<String> {
    let id = call.get("id")?.as_str()?;
    if !matches!(id, "native.choice.each" | "native.choice.bid") {
        return None;
    }
    let params = call.get("params").and_then(|p| p.as_object());
    let params = params.map(|p| p.clone().into_iter().collect());
    if id == "native.choice.bid" {
        let sound = params.and_then(|p| bid_store(&p)).is_some();
        return (!sound).then(|| {
            "native.choice.bid: needs a `store` word, and `start` can only be ANY".into()
        });
    }
    params.and_then(|p| each_choice(&p)).is_none().then(|| {
        "native.choice.each: needs `players`, a NUMBER or MODE `choice` and a `store` word".into()
    })
}

impl World {
    pub(in crate::api) fn lessons_allowed(format: &crate::format::FormatConfig) -> bool {
        !format
            .leader
            .as_ref()
            .is_some_and(|c| c.enabled && !c.non_cr)
    }

    // CR 701.48a. A Lesson card from outside the game, shown to every player.
    fn learn_lesson(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
    ) -> Result<(), Interrupt> {
        let player = ctx.controller;
        let mut cards = self.outside_candidates(player);
        cards.retain(|c| {
            self.outside_face(c)
                .is_some_and(|f| f.subtypes.iter().any(|s| s == "Lesson"))
        });
        if cards.is_empty() {
            return Ok(());
        }
        let asked = ("Lesson", "CR 701.48a");
        let Some(at) = Self::ask_outside(choices, ctx, player, &cards, asked, (true, true))? else {
            return Ok(());
        };
        let request = MoveRequest::new(ZoneKind::Hand);
        match self.bring_in(choices, player, &cards[at], request)? {
            Some(id) => self.show_action_object(id),
            None => Ok(()),
        }
    }

    /// Makes the card `id`, exiled face down, foretold. With `less` it also has the foretell cost
    /// that is its mana cost reduced by that much generic mana (CR 118.7a).
    fn become_foretold(
        &mut self,
        ctx: &EvalContext,
        id: ObjectId,
        less: Option<u32>,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
        let owner = self
            .zones
            .object(id)
            .filter(|o| o.zone == ZoneId::Exile && o.face_down)
            .map(|o| o.owner);
        let Some(owner) = owner else {
            return Ok(());
        };
        self.play
            .knowledge
            .grant_look(&self.zones, id, owner)
            .map_err(|_| invalid())?;
        let mana = self.face(id).and_then(|f| f.mana_cost.clone());
        if let (Some(mut less), Some(mana)) = (less, mana) {
            let mut left = Vec::new();
            for symbol in mana.symbols() {
                match symbol {
                    ManaSymbol::Generic(n) => {
                        let paid = (*n).min(less);
                        less -= paid;
                        if *n > paid {
                            left.push(ManaSymbol::Generic(n - paid));
                        }
                    }
                    other => left.push(*other),
                }
            }
            if left.is_empty() {
                left.push(ManaSymbol::Generic(0));
            }
            let cost = ManaCostDSL::new(left).map_err(|_| invalid())?;
            let ability = serde_json::from_value(serde_json::json!({
                "kind":"KEYWORD","abilityId":"foretold.cost","keyword":"FORETELL",
                "params":{"cost":[{"cost":"PAY_MANA","mana":cost.to_string()}]}
            }))
            .map_err(|_| invalid())?;
            let given = self.given_ability(ctx, &ability)?;
            self.give_abilities(id, ctx.controller, &[given])?;
        }
        self.play.exiled.insert(
            id,
            (owner, self.game.turn().turn_number(), "FORETELL".to_owned()),
        );
        self.record_foretold(id);
        Ok(())
    }

    pub(super) fn show_action_object(&mut self, object: ObjectId) -> Result<(), Interrupt> {
        self.play
            .knowledge
            .reveal_to_all(&self.zones, object)
            .map_err(|_| invalid())?;
        self.publish(Domain::CardRevealed { object });
        Ok(())
    }

    /// CR 608.2d. A bidding that the controller of the effect starts at 0. In turn order, each player
    /// may top the high bid, until it stands. The Memory of the source keeps the high bidder as
    /// `chosenPlayer` and the bid as the number `<store>`.
    fn life_bid(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<(), Interrupt> {
        use crate::memory::ChoiceValue as Stored;
        let (store, any) = bid_store(params).ok_or_else(invalid)?;
        let mut seats = self.game.turn_order().to_vec();
        seats.retain(|p| !self.has_lost(*p));
        let mut at = seats
            .iter()
            .position(|p| *p == ctx.controller)
            .ok_or_else(invalid)?;
        let (mut leader, mut high, mut passed) = (ctx.controller, 0i64, 1usize);
        if any {
            high = self.bid_of(choices, ctx, 0)?;
        }
        while passed < seats.len() && high < i64::MAX && !self.work_spent() {
            at = (at + 1) % seats.len();
            let player = seats[at];
            let mut own = ctx.clone();
            own.controller = player;
            if !effects::ask_yes_no(choices, &own, player, "CR 608.2d")? {
                passed += 1;
                continue;
            }
            high = self.bid_of(choices, &own, high + 1)?;
            (leader, passed) = (player, 1);
        }
        if let Some(source) = ctx.source {
            let memory = self.memories.get_mut_or_default(source);
            memory.set_choice("chosenPlayer", Stored::Player(leader));
            memory.set_choice(&store, Stored::Number(high));
        }
        Ok(())
    }

    /// The public bid of the controller of `ctx`, `least` or more.
    fn bid_of(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        least: i64,
    ) -> Result<i64, Interrupt> {
        let raw = serde_json::json!({"chooser":{"ref":"CONTROLLER"},"kind":"NUMBER",
            "min":{"LITERAL":least}});
        let spec = serde_json::from_value(raw).map_err(|_| invalid())?;
        let kept = self.kept_choice(choices, ctx, (&spec, "chosenNumber"), None, None)?;
        let Some((_, ChoiceValue::Number(n), _)) = kept.first() else {
            return Err(invalid());
        };
        self.publish(Domain::VoteCast {
            player: ctx.controller,
            target: None,
            label: Some(n.to_string()),
            known_to: None,
        });
        Ok(*n)
    }

    /// CR 101.4, 608.2d. Each of several players chooses a number or a word in secret. When they all
    /// have, the choices become public and are kept as numbers in the Memory of the source:
    /// `<store>.player.<id>` for each player, a word as its place in the list, `<store>.max` and
    /// `<store>.min` for numbers, `<store>.count.<word>` for words.
    fn choices_of_each(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<(), Interrupt> {
        use crate::memory::ChoiceValue as Stored;
        use fineprint_dsl::choice::ChoiceCandidates;
        let (players, spec, store) = each_choice(params).ok_or_else(invalid)?;
        let mut seats = Vec::new();
        for players in &players {
            let found = interp::resolve_players(self, ctx, players).map_err(|_| invalid())?;
            seats.extend(found.items);
        }
        let mut seen = std::collections::BTreeSet::new();
        seats.retain(|p| seen.insert(*p) && !self.has_lost(*p));
        let mut chosen = Vec::new();
        for player in seats {
            let mut own = ctx.clone();
            own.controller = player;
            let kept = self.kept_choice(choices, &own, (&spec, each_key(&spec)), None, None)?;
            chosen.extend(kept.into_iter().map(|(_, value, _)| (player, value)));
        }
        let words: &[String] = match &spec.candidates {
            Some(ChoiceCandidates::Enum(words)) => words,
            _ => &[],
        };
        let mut numbers = std::collections::BTreeMap::new();
        for word in words {
            numbers.insert(format!("{store}.count.{word}"), 0);
        }
        for (player, value) in chosen {
            let (n, label) = match value {
                Stored::Number(n) => {
                    let top = numbers.entry(format!("{store}.max")).or_insert(n);
                    *top = n.max(*top);
                    let least = numbers.entry(format!("{store}.min")).or_insert(n);
                    *least = n.min(*least);
                    (n, n.to_string())
                }
                Stored::Anchor(word) => {
                    if let Some(count) = numbers.get_mut(&format!("{store}.count.{word}")) {
                        *count += 1;
                    }
                    let chose = crate::memory::CHOSE;
                    numbers.insert(format!("{store}{chose}{word}.player.{}", player.get()), 1);
                    let at = words.iter().position(|w| *w == word).unwrap_or(0);
                    (i64::try_from(at + 1).unwrap_or(0), word)
                }
                _ => return Err(invalid()),
            };
            numbers.insert(format!("{store}.player.{}", player.get()), n);
            self.publish(Domain::VoteCast {
                player,
                target: None,
                label: Some(label),
                known_to: None,
            });
        }
        if words.is_empty() {
            for end in ["max", "min"] {
                numbers.entry(format!("{store}.{end}")).or_insert(0);
            }
        }
        if let Some(source) = ctx.source {
            for (key, n) in numbers {
                self.memories
                    .get_mut_or_default(source)
                    .set_choice(&key, Stored::Number(n));
            }
        }
        Ok(())
    }

    // CR 607.2d. A permanent keeps the word that one of its triggered abilities chose, where
    // its other abilities find an entry choice. CR 400.7: one that left has nothing to keep.
    fn store_word(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<(), Interrupt> {
        use crate::memory::ChoiceValue as Stored;
        use fineprint_dsl::choice::ChoiceKind;
        let spec: fineprint_dsl::choice::ChoiceSpec =
            serde_json::from_value(params.get("choice").ok_or_else(invalid)?.clone())
                .map_err(|_| invalid())?;
        let key = params
            .get("store")
            .and_then(|v| v.as_str())
            .ok_or_else(invalid)?;
        if super::entry_choices::keeps(&spec, key) {
            let chosen = self.kept_choice(choices, ctx, (&spec, key), None, None)?;
            if let Some(source) = ctx.source.filter(|id| self.permanents.get(*id).is_some()) {
                self.keep(source, &chosen);
                self.refresh_statics(&[source])?;
            }
            return Ok(());
        }
        let stored: fn(String) -> Stored = match (spec.kind, key) {
            // Names chosen one after another, so that a later ability can read all of them.
            (ChoiceKind::CardName, "chosenName" | "chosenName2" | "chosenName3") => {
                Stored::CardName
            }
            (ChoiceKind::Color, "chosenColor") => Stored::Color,
            (ChoiceKind::CreatureType, "chosenType") => Stored::CreatureType,
            (ChoiceKind::CardType, "chosenType") => Stored::CardType,
            (ChoiceKind::Mode, "chosenDirection") => Stored::Anchor,
            _ => return Err(invalid()),
        };
        let word = match (&spec.candidates, ctx.source) {
            // CR 608.2d. One of two directions, known by the words of an entry choice.
            (Some(fineprint_dsl::choice::ChoiceCandidates::Enum(words)), Some(source))
                if spec.kind == ChoiceKind::Mode =>
            {
                if words
                    .iter()
                    .any(|w| !matches!(w.as_str(), "LEFT" | "RIGHT"))
                {
                    return Err(invalid());
                }
                super::replacement::text(
                    choices,
                    ctx.controller,
                    source,
                    "ANCHOR_WORD",
                    words.clone(),
                )?
            }
            _ if spec.kind == ChoiceKind::Mode => return Err(invalid()),
            _ => effects::choose_word(self, choices, ctx, &spec, ctx.controller)?,
        };
        if let Some(source) = ctx.source.filter(|id| {
            self.zones
                .object(*id)
                .is_some_and(|o| o.zone == ZoneId::Battlefield)
        }) {
            self.memories
                .get_mut_or_default(source)
                .set_choice(key, stored(word));
            // CR 607.2d. The linked static abilities read the choice as they are compiled.
            self.refresh_statics(&[source])?;
        }
        Ok(())
    }

    pub(super) fn run_action_native(
        &mut self,
        call: &NativeCall<'_>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<NativeOutput, Interrupt> {
        let mut ctx = self
            .play
            .hooks
            .current
            .clone()
            .unwrap_or_else(|| EvalContext::new(call.controller));
        ctx.controller = call.controller;
        ctx.source = call.source;
        let controller = ctx.controller;
        let mut out = NativeOutput::default();
        let mut batch = Vec::new();
        let objects = |host: &Self, key: &str| -> Result<Vec<ObjectId>, Interrupt> {
            let selector =
                serde_json::from_value(call.params.get(key).ok_or_else(invalid)?.clone())
                    .map_err(|_| invalid())?;
            Ok(interp::select_objects(host, &ctx, &selector)
                .map_err(|_| invalid())?
                .items)
        };
        let id = call.key.id();
        if crate::format::ext_carnival::exclusive_action(id)
            && !crate::format::ext_carnival::enabled(&self.format)
        {
            return Err(unsupported(id));
        }
        match id {
            "native.ability.gain"
            | "native.action.discard_or_sacrifice"
            | "native.choice.divided"
            | "native.choice.numbers"
            | "native.control.pass"
            | "native.copy.abilities"
            | "native.stack.choose_new_targets"
            | "native.zone.return_in_untap_step"
            | "native.zone.sacrifice_and_return"
            | "native.life.redistribute"
            | "native.permanent.reveal_face_down"
            | "native.player.keep"
            | "native.text.change"
            | "native.zone.random_pile" => {
                self.run_shared_native(id, choices, &ctx, call.params)?;
            }
            id if super::table_natives::TABLE_NATIVES.contains(&id) => {
                self.run_table_native(id, choices, &ctx, call.params)?;
            }
            "native.attach.return_auras"
            | "native.choice.guess"
            | "native.choice.offer"
            | "native.combat.exchange_blocks"
            | "native.control.spell"
            | "native.zone.exile_noted"
            | "native.zone.return_noted"
            | "native.zone.split_piles" => {
                self.run_procedure(id, choices, &ctx, call.params)?;
            }
            "native.ability.resolves_anyway"
            | "native.ability.share"
            | "native.ability.uncopyable"
            | "native.action.sacrifice_each"
            | "native.choice.cast_spell"
            | "native.choice.word"
            | "native.combat.destroy_blocked"
            | "native.damage.last_source"
            | "native.spell.exchange_control"
            | "native.spell.gain_control"
            | "native.spell.give_ability"
            | "native.spell.random_targets"
            | "native.spell.to_library_instead"
            | "native.zone.chosen_pile"
            | "native.trigger.unless_paid" => {
                self.run_special_native(id, choices, &ctx, call.params)?;
            }
            "native.card.change_owner" => self.change_owners(choices, &ctx, call.params)?,
            "native.note.creature_type" => {
                self.note_creature_type(choices, &ctx, call.params)?;
            }
            "native.digital" => self.digital_action(&mut out, choices, &ctx, call.params)?,
            "native.choice.store" if call.params.len() == 2 => {
                self.store_word(choices, &ctx, call.params)?;
            }
            "native.choice.bid" => self.life_bid(choices, &ctx, call.params)?,
            "native.choice.each" => self.choices_of_each(choices, &ctx, call.params)?,
            // CR 607.2d, 701.20a. What was chosen in secret for the source becomes public.
            "native.choice.reveal" if call.params.len() == 1 => {
                let key = call.params.get("store").and_then(|v| v.as_str());
                let key = key.ok_or_else(invalid)?.to_owned();
                if let Some(source) = ctx.source.filter(|id| self.memories.get(*id).is_some()) {
                    self.memories.get_mut_or_default(source).reveal_choice(&key);
                }
            }
            // CR 104.1. An effect makes the whole game a draw.
            "native.game.result"
                if call.params.len() == 1
                    && call.params.get("outcome").is_some_and(|v| v == "DRAW") =>
            {
                if self.limited_influence(controller).is_some() {
                    return Err(unsupported(id));
                }
                if self.game_over.is_none() {
                    self.disclose_faces(None);
                    self.game_over = Some(GameOver {
                        winners: Vec::new(),
                        losers: Vec::new(),
                        reason: GameOverReason::Draw,
                    });
                }
            }
            // CR 103.1, 101.4. The turns go the other way around the table from now on.
            "native.game.reverse_turn_order" if call.params.is_empty() => {
                let mut order = self.game.turn_order().to_vec();
                order.reverse();
                self.game
                    .set_turn_order(order)
                    .map_err(|e| failure(format!("{e:?}")))?;
                self.refresh_rules()?;
            }
            // CR 107.3a. The X of a spell on the stack, wherever the spell reads it, is doubled.
            "native.spell.double_x" if call.params.len() == 1 => {
                for id in objects(self, "objects")? {
                    let spell = (self.zones.object(id)).is_some_and(|o| o.zone == ZoneId::Stack);
                    let old = (self.memories.get(id)).and_then(|m| m.spell_history().cloned());
                    if spell && let Some(mut history) = old {
                        history.x_value = history.x_value.map(|x| x.saturating_mul(2));
                        self.memories
                            .get_mut_or_default(id)
                            .set_spell_history(history);
                    }
                }
            }
            // CR 107.3a. The X of a spell or of an activated ability on the stack becomes a number.
            "native.spell.set_x"
                if call.params.len() == 2 && call.params.contains_key("objects") =>
            {
                let value = call.params.get("value").and_then(serde_json::Value::as_i64);
                let value = value.filter(|n| *n >= 0).ok_or_else(invalid)?;
                let raw = serde_json::from_value(call.params["objects"].clone())
                    .map_err(|_| invalid())?;
                for id in self.stack_entries_of(&ctx, &raw)? {
                    self.set_stack_x(id, value);
                }
            }
            // CR 508.4, 508.4a. Creatures that are on the battlefield are attacking from now on.
            // They were never declared as attackers.
            "native.combat.become_attacking"
                if call.params.contains_key("objects")
                    && call
                        .params
                        .keys()
                        .all(|k| matches!(k.as_str(), "objects" | "defender")) =>
            {
                let defender = match call.params.get("defender") {
                    None => None,
                    Some(raw) => {
                        let who = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                        let who = crate::effects::players_of(self, &ctx, &who)?;
                        let [one] = who.as_slice() else {
                            return Ok(out);
                        };
                        Some(*one)
                    }
                };
                let attacking = crate::combat::BlockHost::attackers(self);
                let mut joining = objects(self, "objects")?;
                joining.retain(|id| !attacking.contains(id));
                self.put_attacking(choices, &joining, defender)?;
            }
            // CR 122.1. For each kind of counter among some objects, a counter of that kind on one
            // of the others.
            "native.counters.each_kind"
                if call.params.len() == 2
                    && call.params.contains_key("from")
                    && call.params.contains_key("to") =>
            {
                let mut kinds = std::collections::BTreeSet::new();
                for id in objects(self, "from")? {
                    let held = effects::TokenHost::object_counters(self, id);
                    kinds.extend(
                        held.into_iter()
                            .filter(|(_, n)| *n > 0)
                            .map(|(kind, _)| kind),
                    );
                }
                let to = objects(self, "to")?;
                for kind in kinds {
                    let mut candidates = to.clone();
                    candidates.retain(|&id| effects::EffectHost::can_put_counter(self, id, &kind));
                    let chosen = effects::choose_objects(
                        self,
                        choices,
                        &ctx,
                        ObjectChoice {
                            spec: None,
                            default_chooser: controller,
                            candidates,
                            min: 1,
                            max: 1,
                            cr: "CR 608.2h",
                        },
                    )?;
                    batch.extend(chosen.first().map(|&id| GameEvent::AddCounters {
                        target: crate::events::CounterTarget::Object(id),
                        kind,
                        amount: 1,
                    }));
                }
            }
            // CR 702.26. Permanents phase in and others phase out in one event.
            "native.action.phase" if call.params.len() == 2 => {
                let side = |key: &str| {
                    let raw = call.params.get(key).ok_or_else(invalid)?;
                    serde_json::from_value(raw.clone()).map_err(|_| invalid())
                };
                self.phase_by_effect(&ctx, &side("phaseIn")?, &side("phaseOut")?)?;
            }
            // CR 709.5f, 709.5g. The player chooses a half that can be unlocked or locked.
            "native.action.door"
                if call
                    .params
                    .keys()
                    .all(|k| matches!(k.as_str(), "objects" | "action")) =>
            {
                let locks = match call.params.get("action").and_then(|v| v.as_str()) {
                    Some("UNLOCK") => false,
                    Some("LOCK_OR_UNLOCK") => true,
                    _ => return Err(invalid()),
                };
                for room in objects(self, "objects")? {
                    self.turn_door(choices, controller, room, locks)?;
                }
            }
            "native.game.result" if call.params.len() == 2 => {
                let win = match call.params.get("outcome").and_then(|v| v.as_str()) {
                    Some("WIN") => true,
                    Some("LOSE") => false,
                    _ => return Err(invalid()),
                };
                let who =
                    serde_json::from_value(call.params.get("player").ok_or_else(invalid)?.clone())
                        .map_err(|_| invalid())?;
                let players = interp::resolve_players(self, &ctx, &who)
                    .map_err(|_| invalid())?
                    .items;
                if win && players.len() > 1 {
                    return Err(invalid());
                }
                self.result_effect(choices, win, players)?;
            }
            // CR 701.31a–c, 901.11. A direct instruction neither rolls nor pays for the die.
            "native.action.travel" if call.params.is_empty() => {
                if !crate::format::world_tour::enabled(&self.format) {
                    return Err(unsupported(id));
                }
                if self.play.variants.controller != Some(controller) {
                    return Err(invalid());
                }
                self.travel(false)?;
            }
            // CR 314.7, 701.32, 701.33. A supplied selector may identify
            // one face-up scheme. A vanished reference never means "top".
            "native.action.abandon" | "native.action.set_in_motion"
                if call.params.keys().all(|k| k == "scheme") =>
            {
                if !crate::format::raid_boss::enabled(&self.format) {
                    return Err(unsupported(id));
                }
                let scheme = if call.params.is_empty() {
                    None
                } else {
                    match objects(self, "scheme")?.as_slice() {
                        [] => return Ok(out),
                        [scheme] => Some(*scheme),
                        _ => return Err(invalid()),
                    }
                };
                if id == "native.action.abandon" {
                    self.abandon_scheme(scheme.or(ctx.source).ok_or_else(invalid)?)?;
                } else {
                    self.set_in_motion(controller, scheme)?;
                }
            }
            // CR 701.45a. Both v1 spellings keep their own journal key.
            "native.action.assemble" | "native.action.assemble_a_device"
                if call.params.is_empty() =>
            {
                self.open_supplement(choices, controller, true, ctx.source)?;
            }
            "native.action.open_a_venue" if call.params.is_empty() => {
                self.open_supplement(choices, controller, false, None)?;
            }
            "native.action.claim_prize" if call.params.is_empty() => {
                self.claim_prize(controller, ctx.source)?
            }
            "native.action.roll_to_visit_your_venues" if call.params.is_empty() => {
                self.chosen_visit_roll(choices, controller)?;
            }
            crate::format::subgames::START => {
                let store: Option<String> = super::shared_natives::read_opt(&call.params, "store")?;
                super::shared_natives::only(&call.params, &["store"])?;
                let sound =
                    |s: &String| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
                if store.as_ref().is_some_and(|s| !sound(s)) {
                    return Err(super::shared_natives::invalid());
                }
                let kept = ctx.source.zip(store.as_deref());
                self.start_subgame(controller, choices, kept)?
            }
            // CR 701.69a. This is not regeneration and does not remove the permanent from combat.
            "native.action.heal" | "native.damage.remove_all" if call.params.len() == 1 => {
                for id in objects(self, "objects")? {
                    self.events.markers_mut().heal(id);
                }
            }
            // CR 122.5. Counters of several kinds go from one permanent to another in one action.
            "native.counters.move"
                if call
                    .params
                    .keys()
                    .all(|k| matches!(k.as_str(), "from" | "to" | "kinds" | "store")) =>
            {
                let lacking = match call.params.get("kinds").and_then(|v| v.as_str()) {
                    Some("LACKING") => true,
                    Some("CHOSEN") => false,
                    _ => return Err(invalid()),
                };
                let store = call
                    .params
                    .get("store")
                    .map(|v| v.as_str().ok_or_else(invalid));
                let store = store.transpose()?.map(str::to_owned);
                let (from, to) = (objects(self, "from")?, objects(self, "to")?);
                let moved = match (from.as_slice(), to.as_slice()) {
                    ([from], [to]) => {
                        effects::move_kinds(self, choices, &ctx, (*from, *to), lacking)?
                    }
                    ([], _) | (_, []) => 0,
                    _ => return Err(invalid()),
                };
                if let Some(store) = store
                    && let Some(source) = ctx.source.filter(|id| self.memories.get(*id).is_some())
                {
                    self.memories
                        .get_mut_or_default(source)
                        .set_choice(&store, ChoiceValue::Number(moved));
                }
            }
            // CR 607.2a. An ability that an effect gives to an object, or to a token that it
            // creates, names a card or a permanent that this effect knows.
            "native.link.give"
                if call.params.len() == 3
                    && call
                        .params
                        .keys()
                        .all(|k| matches!(k.as_str(), "to" | "objects" | "linkId")) =>
            {
                let link = call.params.get("linkId").and_then(|v| v.as_str());
                let link = link
                    .filter(|k| !k.trim().is_empty())
                    .ok_or_else(invalid)?
                    .to_owned();
                let (to, mut named) = (objects(self, "to")?, objects(self, "objects")?);
                named.sort_unstable();
                named.dedup();
                for &id in &to {
                    if self.zones.object(id).is_none() {
                        continue;
                    }
                    if link == "chosenObject" {
                        match named.as_slice() {
                            [] => {}
                            [one] => self
                                .memories
                                .get_mut_or_default(id)
                                .set_choice(&link, ChoiceValue::Object(*one)),
                            _ => return Err(invalid()),
                        }
                        continue;
                    }
                    effects::FlowHost::remember(
                        self,
                        Some(id),
                        &link,
                        fineprint_dsl::effect::MemoryStore::Linked,
                        effects::Remembered::Objects(named.clone()),
                    )
                    .map_err(Interrupt::Error)?;
                }
                self.refresh_statics(&to)?;
            }
            // CR 404.2. Everyone sees the new order.
            "native.zone.reorder_graveyard"
                if call.params.is_empty()
                    || call.params.len() == 1
                        && call.params.get("random").is_some_and(|flag| *flag == true) =>
            {
                let mut cards = self.zones.contents(ZoneId::Graveyard(controller));
                if !call.params.is_empty() {
                    self.game.prng_mut().shuffle(&mut cards);
                    self.zones
                        .order_graveyard(controller, cards)
                        .map_err(|e| failure(e.to_string()))?;
                } else if cards.len() > 1 {
                    let order = fineprint_dsl::choice::ChoiceSpec::new(
                        PlayerSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Controller),
                        fineprint_dsl::choice::ChoiceKind::Order,
                    );
                    let top = effects::ask_top_order(
                        choices,
                        &ctx,
                        controller,
                        cards.clone(),
                        &cards,
                        &order,
                    )?;
                    self.zones
                        .order_graveyard(controller, top)
                        .map_err(|e| failure(e.to_string()))?;
                }
            }
            // CR 710.2, 710.4. Only a flip card has another half to show, and a permanent never
            // becomes unflipped again.
            "native.permanent.flip" if call.params.len() == 1 => {
                let mut flipped = vec![];
                for id in objects(self, "objects")? {
                    let flips = self.parts(id).iter().any(|card| {
                        self.defs
                            .get(card)
                            .is_some_and(|d| d.layout == fineprint_dsl::card::LayoutBehavior::Flip)
                    });
                    let unflipped = self.permanents.get(id).is_some_and(|p| {
                        let status = p.status();
                        !status.flipped && !status.phased_out
                    });
                    if flips && unflipped {
                        self.permanents
                            .set_flipped(id, true)
                            .map_err(|e| failure(e.to_string()))?;
                        flipped.push(id);
                    }
                }
                if !flipped.is_empty() {
                    self.refresh_statics(&flipped)?;
                }
            }
            // CR 702.143. A card that is exiled face down becomes foretold, perhaps with a cost
            // that the effect gives it. Its owner may cast it on a later turn.
            "native.action.foretell"
                if call
                    .params
                    .keys()
                    .all(|k| k == "objects" || k == "costReduction") =>
            {
                let less = match call.params.get("costReduction") {
                    None => None,
                    Some(n) => Some(
                        n.as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or_else(invalid)?,
                    ),
                };
                for id in objects(self, "objects")? {
                    self.become_foretold(&ctx, id, less)?;
                }
            }
            // CR 702.170. Only a face-up card in exile can become plotted, and its owner may cast it.
            "native.action.plot" if call.params.len() == 1 => {
                for id in objects(self, "objects")? {
                    let owner = self
                        .zones
                        .object(id)
                        .filter(|o| o.zone == ZoneId::Exile && !o.face_down)
                        .map(|o| o.owner);
                    if let Some(owner) = owner
                        && !self.play.exiled.get(&id).is_some_and(|e| e.2 == "PLOT")
                    {
                        self.plotted(owner, id)?;
                    }
                }
            }
            "native.permanent.become_copy" => {
                self.become_copy_native(&ctx, call.params)?;
            }
            // CR 508.4. They attack without being declared as attackers.
            "native.combat.become_attacking"
                if call
                    .params
                    .keys()
                    .all(|k| k == "objects" || k == "onlyAttacked") =>
            {
                let attacked = match call.params.get("onlyAttacked") {
                    None => false,
                    Some(v) if *v == true => true,
                    Some(_) => return Err(invalid()),
                };
                for id in objects(self, "objects")? {
                    self.become_attacking(choices, controller, id, attacked)?;
                }
            }
            "native.combat.reselect_attack"
                if call
                    .params
                    .keys()
                    .all(|k| k == "objects" || k == "onlyPlayers") =>
            {
                let only_players = match call.params.get("onlyPlayers") {
                    None => false,
                    Some(v) if *v == true => true,
                    Some(_) => return Err(invalid()),
                };
                for id in objects(self, "objects")? {
                    self.reselect_attack(choices, controller, id, None, only_players)?;
                }
            }
            // CR 701.46a. The mark is gone with the turn, or with the next time that it adapts.
            "native.counters.ignore_to_adapt" if call.params.len() == 1 => {
                let turn =
                    ChoiceValue::Number(i64::try_from(self.turn_number()).unwrap_or(i64::MAX));
                for id in objects(self, "objects")? {
                    if self.permanents.get(id).is_some() {
                        let memory = self.memories.get_mut_or_default(id);
                        memory.set_choice(BLIND_ADAPT, turn.clone());
                    }
                }
            }
            // CR 508.7a. The effect names the player whom they attack from now on.
            "native.combat.reselect_attack"
                if call.params.len() == 2 && call.params.contains_key("to") =>
            {
                let to =
                    serde_json::from_value(call.params["to"].clone()).map_err(|_| invalid())?;
                let to = crate::effects::players_of(self, &ctx, &to)?;
                if let [to] = to.as_slice() {
                    for id in objects(self, "objects")? {
                        self.reselect_attack(choices, controller, id, Some(*to), false)?;
                    }
                }
            }
            // CR 701.3. Name the old host so simultaneous reattachment cannot be undone.
            "native.permanent.unattach" if call.params.len() == 1 => {
                for attachment in objects(self, "objects")? {
                    if let Some(host) = self.permanents.attached_to(attachment) {
                        batch.push(GameEvent::UnattachFrom { attachment, host });
                    }
                }
            }
            // CR 101.4, 118.12a, 701.21a. Every player chooses, then every player may pay, and then
            // what nobody paid for is sacrificed at the same time.
            "native.action.sacrifice_unless_paid" if call.params.len() == 3 => {
                if call
                    .params
                    .get("greatest")
                    .is_none_or(|v| v != "MANA_VALUE")
                {
                    return Err(invalid());
                }
                let raw = call.params.get("players").ok_or_else(invalid)?;
                let players = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                let players = crate::effects::players_of(self, &ctx, &players)?;
                let all = objects(self, "objects")?;
                let mut chosen = vec![];
                for p in players {
                    let own: Vec<_> = all
                        .iter()
                        .filter(|id| self.live_controller(**id) == Some(p))
                        .filter_map(|id| Some((*id, self.object(*id)?.mana_value)))
                        .collect();
                    let most = own.iter().map(|(_, value)| *value).max();
                    let tied = own.into_iter().filter(|(_, value)| Some(*value) == most);
                    let picked = effects::choose_objects(
                        self,
                        choices,
                        &ctx,
                        ObjectChoice {
                            spec: None,
                            default_chooser: p,
                            candidates: tied.map(|(id, _)| id).collect(),
                            min: 1,
                            max: 1,
                            cr: "CR 701.21a",
                        },
                    )?;
                    chosen.extend(picked.first().map(|id| (p, *id)));
                }
                let mut unpaid = vec![];
                for (p, object) in chosen {
                    // CR 118.6. What has no mana cost can't be paid for. An X is 0 (CR 107.3g).
                    let cost = self
                        .object(object)
                        .and_then(|view| view.characteristics.mana_cost)
                        .and_then(|cost| {
                            let symbols = cost.symbols().iter().copied();
                            let fixed = symbols.filter(|s| {
                                !matches!(s, fineprint_dsl::mana::ManaSymbol::Variable(_))
                            });
                            fineprint_dsl::mana::ManaCostDSL::new(fixed.collect()).ok()
                        });
                    if let Some(mana) = cost {
                        let items = [fineprint_dsl::ability::CostAST::PayMana { mana }];
                        if self.pay_unless_cost(choices, p, &items, ctx.source)? {
                            continue;
                        }
                    }
                    unpaid.push((p, object));
                }
                // A payment can have moved one of them. No one sacrifices what they don't control.
                unpaid.retain(|(p, object)| self.live_controller(*object) == Some(*p));
                batch.extend(unpaid.into_iter().map(|(_, object)| GameEvent::ZoneChange {
                    object,
                    request: MoveRequest::new(ZoneKind::Graveyard),
                    cause: crate::events::ZoneChangeCause::Sacrifice,
                }));
            }
            // CR 701.4a, 701.4b. Snapshot the selected quality before the reveal.
            "native.action.behold" if call.params.len() == 1 => {
                let candidates = objects(self, "quality")?
                    .into_iter()
                    .filter(|id| {
                        self.zones
                            .object(*id)
                            .is_some_and(|o| o.zone == ZoneId::Hand(controller))
                            || self
                                .permanents
                                .get(*id)
                                .is_some_and(|p| p.controller() == controller)
                    })
                    .collect();
                let selected = effects::choose_objects(
                    self,
                    choices,
                    &ctx,
                    ObjectChoice {
                        spec: None,
                        default_chooser: controller,
                        candidates,
                        min: 1,
                        max: 1,
                        cr: "CR 701.4a",
                    },
                )?;
                if let Some(&id) = selected.first() {
                    if self
                        .zones
                        .object(id)
                        .is_some_and(|o| o.zone == ZoneId::Hand(controller))
                    {
                        self.show_action_object(id)?;
                    }
                    if let Some(source) = ctx.source {
                        self.memories.get_mut_or_default(source).set_choice(
                            "action.behold.chosen",
                            ChoiceValue::Number(i64::try_from(id.get()).map_err(|_| invalid())?),
                        );
                    }
                }
            }
            // CR 701.30a–d. Reveal both, decide in APNAP order, then reposition.
            "native.action.clash" if call.params.keys().all(|k| k == "opponent") => {
                let mut opponents = crate::interp::InterpEnv::players(self);
                opponents.retain(|&p| crate::interp::InterpEnv::opponents(self, p, controller));
                if let Some(raw) = call.params.get("opponent") {
                    let sel: PlayerSelectorAST =
                        serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                    let named = interp::resolve_players(self, &ctx, &sel)
                        .map_err(|_| invalid())?
                        .items;
                    opponents.retain(|p| named.contains(p));
                }
                // CR 701.30b. The clashing player chooses the opponent.
                use crate::choice::{
                    ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceType, PendingChoiceRequest,
                    ValidatorContract, ValidatorRule,
                };
                let other = match opponents.as_slice() {
                    [] => {
                        // CR 609.3. A missing opponent cannot make the
                        // following condition reuse an earlier result.
                        if let Some(source) = ctx.source {
                            self.memories
                                .get_mut_or_default(source)
                                .set_choice("action.clash.won", ChoiceValue::Number(0));
                        }
                        return Ok(out);
                    }
                    &[only] => only,
                    &[first, ..] => {
                        let request = PendingChoiceRequest {
                            request_id: choices.next_request_id(),
                            chooser: controller,
                            choice_type: ChoiceType::ChoosePlayer,
                            reason: ChoiceReason {
                                cr: "CR 701.30b".into(),
                                source: ctx.source,
                            },
                            min: 1,
                            max: 1,
                            hidden: false,
                            reveal_to: vec![],
                            default_on_timeout: ChoiceResponse::SubmitPlayer { player: first },
                            options: ChoiceOptions::Validator(ValidatorContract {
                                min: 1,
                                max: 1,
                                rule: ValidatorRule::Payload,
                            }),
                            payload: ChoicePayload::ChoosePlayer { players: opponents },
                        };
                        let answer = choices.ask(request.clone())?;
                        request
                            .validate(&answer)
                            .map_err(|e| Interrupt::Error(ChoiceError::Procedure(e)))?;
                        let ChoiceResponse::SubmitPlayer { player } = answer else {
                            return Err(failure("expected a player".into()));
                        };
                        player
                    }
                };
                let mut players = self.game.turn_order().to_vec();
                if let Some(i) = players
                    .iter()
                    .position(|p| Some(*p) == self.active_player())
                {
                    players.rotate_left(i);
                }
                let mut revealed = Vec::new();
                for p in players
                    .into_iter()
                    .filter(|&p| p == controller || p == other)
                {
                    if let Some(&id) = self.library(p).first() {
                        self.show_action_object(id)?;
                        revealed.push((p, id, self.object(id).ok_or_else(invalid)?.mana_value));
                    }
                }
                let mut bottom = Vec::new();
                for &(p, id, _) in &revealed {
                    if effects::ask_yes_no(choices, &ctx, p, "CR 701.30a")? {
                        bottom.push(id);
                    }
                }
                if !bottom.is_empty() {
                    self.put_library_bottom(&bottom)?;
                }
                // CR 701.30d. The one with the greater mana value wins, if any.
                let won = |player: PlayerId| {
                    revealed.iter().any(|&(p, _, v)| {
                        p == player && revealed.iter().all(|&(q, _, w)| q == p || w < v)
                    })
                };
                if let Some(source) = ctx.source {
                    self.memories.get_mut_or_default(source).set_choice(
                        "action.clash.won",
                        ChoiceValue::Number(i64::from(won(controller))),
                    );
                }
                use crate::triggers::{EventField, TriggerEvent};
                use fineprint_dsl::ability::{EventKind, FilterValue};
                let events = [controller, other].map(|p| {
                    TriggerEvent::new(vec![EventKind::Clashed])
                        .with_player(p)
                        .with_field("won", EventField::Value(FilterValue::Bool(won(p))))
                });
                self.detect_events(&events)?;
            }
            // CR 701.48a. A player may also decline both branches.
            "native.action.learn"
                if call.params.is_empty()
                    && self.action_instead(
                        choices,
                        fineprint_dsl::ability::EventKind::Learned,
                        None,
                        controller,
                    )? => {}
            "native.action.learn" if call.params.is_empty() => {
                self.note_deeds(
                    fineprint_dsl::ability::EventKind::Learned,
                    &[(controller, None)],
                )?;
                let mut candidates = self.zones.contents(ZoneId::Hand(controller));
                // CR 101.2.
                if self.prohibited(&effects::Prohibited::Discard(controller)) {
                    candidates.clear();
                }
                let chosen = effects::choose_objects(
                    self,
                    choices,
                    &ctx,
                    ObjectChoice {
                        spec: None,
                        default_chooser: controller,
                        candidates,
                        min: 0,
                        max: 1,
                        cr: "CR 701.48a",
                    },
                )?;
                if let Some(&object) = chosen.first() {
                    let report = self.emit(
                        choices,
                        EventBatch::from_events(vec![GameEvent::ZoneChange {
                            object,
                            request: MoveRequest::new(ZoneKind::Graveyard),
                            cause: ZoneChangeCause::Discard,
                        }]),
                    )?;
                    out.bus.push(report);
                    if self.zones.object(object).is_none() {
                        batch.push(GameEvent::Draw { player: controller });
                    }
                } else if Self::lessons_allowed(&self.format) {
                    self.learn_lesson(choices, &ctx)?;
                }
            }
            // CR 701.42a. MELD for a permanent that enters tapped and attacking.
            "native.action.meld" => {
                let mut params = call.params.clone();
                let objects = params
                    .remove("objects")
                    .and_then(|v| serde_json::from_value(v).ok())
                    .filter(|_| params.is_empty())
                    .ok_or_else(|| broken("invalid meld parameters"))?;
                self.meld_cards(choices, &ctx, &objects, true)?;
            }
            // CR 400.11a. Without a sideboard there is nothing to choose outside the game.
            "native.outside.take" => self.take_outside(choices, &ctx, call.params)?,
            "native.outside.cast" => self.cast_outside(choices, &ctx, call.params)?,
            "native.outside.permit" if call.params.is_empty() => self.permit_outside(&ctx)?,
            // CR 701.56a, 702.62. Only suspended cards may be chosen in exile.
            "native.action.time_travel" if call.params.is_empty() => {
                let candidates = self
                    .permanents
                    .ids()
                    .into_iter()
                    .filter(|&id| {
                        self.permanents
                            .get(id)
                            // CR 702.26b.
                            .is_some_and(|p| p.controller() == controller && !p.status().phased_out)
                    })
                    .chain(
                        self.zones
                            .contents(ZoneId::Exile)
                            .into_iter()
                            .filter(|&id| {
                                self.zones
                                    .object(id)
                                    .is_some_and(|o| o.owner == controller && !o.face_down)
                                    && self.face(id).is_some_and(|f| play::keyword(f, "suspend"))
                            }),
                    )
                    .filter(|&id| self.events.markers().counter(id, "time") > 0)
                    .collect();
                for id in effects::choose_objects(
                    self,
                    choices,
                    &ctx,
                    ObjectChoice {
                        spec: None,
                        default_chooser: controller,
                        candidates,
                        min: 0,
                        max: usize::MAX,
                        cr: "CR 701.56a",
                    },
                )? {
                    let target = CounterTarget::Object(id);
                    batch.push(
                        if effects::ask_yes_no(choices, &ctx, controller, "CR 701.56a")? {
                            GameEvent::AddCounters {
                                target,
                                kind: "time".into(),
                                amount: 1,
                            }
                        } else {
                            GameEvent::RemoveCounters {
                                target,
                                kind: "time".into(),
                                amount: 1,
                            }
                        },
                    );
                }
            }
            "native.action.augment" if call.params.is_empty() => {
                if let (Some(source), Some(Some(interp::Referent::Object(target)))) =
                    (ctx.source, ctx.targets.first())
                {
                    self.join_host(source, *target)?;
                }
            }
            "native.mana.add" => self.add_native_mana(call, &ctx)?,
            // CR 106.4. The player loses all unspent mana.
            "native.mana.lose"
                if call.params.keys().all(|key| {
                    matches!(
                        key.as_str(),
                        "player" | "activateLands" | "giveTo" | "countAs"
                    )
                }) =>
            {
                let raw = call.params.get("player").ok_or_else(invalid)?;
                let sel: PlayerSelectorAST =
                    serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                let players = interp::resolve_players(self, &ctx, &sel)
                    .map_err(|_| invalid())?
                    .items;
                match call.params.get("activateLands") {
                    None => {}
                    Some(v) if v == true => {
                        for &p in &players {
                            self.activate_each_land(choices, p)?;
                        }
                    }
                    Some(_) => return Err(invalid()),
                }
                let taker = match call.params.get("giveTo") {
                    None => None,
                    Some(raw) => {
                        let sel: PlayerSelectorAST =
                            serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                        let found = interp::resolve_players(self, &ctx, &sel);
                        found.map_err(|_| invalid())?.items.first().copied()
                    }
                };
                let key = match call.params.get("countAs") {
                    None => None,
                    Some(raw) => Some(
                        raw.as_str()
                            .filter(|key| !key.is_empty())
                            .ok_or_else(invalid)?,
                    ),
                };
                let (mut count, mut given) = (0, vec![]);
                let mut gone = BTreeMap::new();
                let rules = self.live_rules()?;
                for p in players {
                    let becomes = super::cost_laws::lost_becomes(&rules, p);
                    let Some(pool) = self.play.pools.get_mut(&p) else {
                        continue;
                    };
                    let lost = pool.empty();
                    // Mana that becomes other mana instead is not lost.
                    if becomes.is_none() {
                        let n = i64::try_from(lost.len()).unwrap_or(i64::MAX);
                        gone.insert(p, n);
                        count += i64::try_from(lost.len()).unwrap_or(i64::MAX);
                        given.extend(lost.iter().map(|unit| unit.mana_type));
                    }
                    if let Some(mana) = becomes {
                        for mut unit in lost {
                            unit.mana_type = mana;
                            pool.add(unit);
                        }
                    }
                }
                if let Some(p) = taker {
                    let source = ctx.source.ok_or_else(invalid)?;
                    let pool = self.play.pools.entry(p).or_default();
                    for mana in given {
                        pool.add(crate::mana::ManaUnit::new(mana, source));
                    }
                }
                if let Some(key) = key {
                    use crate::effects::FlowHost;
                    self.remember(
                        ctx.source,
                        key,
                        fineprint_dsl::effect::MemoryStore::Memory,
                        effects::Remembered::Value(count),
                    )
                    .map_err(Interrupt::Error)?;
                }
                self.refresh_unspent()?;
                self.lose_life_for_mana(&rules, gone)?;
            }
            "native.mana.note_spent" if call.params.is_empty() => {
                self.note_spent_mana(ctx.source.ok_or_else(invalid)?);
            }
            "native.mana.add_cost_of" => self.add_mana_of_cost(choices, &ctx, &call.params)?,
            _ => return Err(invalid()),
        }
        if !batch.is_empty() {
            out.bus
                .push(self.emit(choices, EventBatch::from_events(batch))?);
        }
        Ok(out)
    }

    /// CR 605.3a. The player activates a mana ability of each land they control that has one they
    /// can activate now.
    fn activate_each_land(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
    ) -> Result<(), Interrupt> {
        for land in self.lands_and_types(Some(p)).into_keys() {
            let mut names = self.mana_abilities(p);
            names.retain(|(id, _)| *id == land);
            let index = if names.len() > 1 {
                let labels = names.iter().map(|(_, name)| name.clone()).collect();
                let picks = Self::payment_modes(choices, p, land, "CR 605.3a", labels, 1)?;
                picks.first().map_or(0, |pick| *pick as usize)
            } else {
                0
            };
            if let Some((_, name)) = names.get(index) {
                // One whose costs turn out not to be payable is not activated.
                let _ = self.activate_mana_atomically(choices, p, land, name, None)?;
            }
        }
        Ok(())
    }

    // CR 106.3, 702.189a. Limit per-call expansion just as the fixed mana ability adapter does.
    fn add_native_mana(
        &mut self,
        call: &NativeCall<'_>,
        ctx: &EvalContext,
    ) -> Result<(), Interrupt> {
        use crate::mana::{ManaRider, ManaType, ManaUnit};
        use fineprint_dsl::mana::ManaSymbol;
        let source = ctx.source.ok_or_else(invalid)?;
        if call.key.version() != 1 {
            return Err(invalid());
        }
        let mut ast = fineprint_dsl::effect::NativeEffectAST::new(call.key.id(), 1);
        ast.params = call.params.clone();
        let output = ast.mana_production().ok_or_else(invalid)?;
        let restriction = Self::mana_restriction(&ast, true).map_err(|_| invalid())?;
        let players = if let Some(raw) = call.params.get("player") {
            let sel: PlayerSelectorAST =
                serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
            interp::resolve_players(self, ctx, &sel)
                .map_err(|_| invalid())?
                .items
        } else {
            vec![ctx.controller]
        };
        let keep = match call.params.get("keepUntil") {
            None => None,
            Some(v) if v == "END_OF_COMBAT" => Some("keep_until_end_of_combat"),
            Some(v) if v == "END_OF_TURN" => Some("keep_until_end_of_turn"),
            _ => return Err(invalid()),
        };
        let origins = self.mana_origins(source);
        let symbols = output.symbols.symbols();
        if symbols.len().saturating_mul(output.amount.get() as usize) > 4096 {
            return Err(invalid());
        }
        let made: Option<Vec<ManaType>> = (0..output.amount.get())
            .flat_map(|_| symbols)
            .map(|symbol| match symbol {
                ManaSymbol::Colored(c) => Some(ManaType::from_color(*c)),
                ManaSymbol::Colorless => Some(ManaType::Colorless),
                _ => None,
            })
            .collect();
        // CR 106.4, 614.1a. What a spell or an ability without a tap adds can be replaced too.
        let made = self
            .output_law(source, false)
            .apply(made.ok_or_else(invalid)?);
        for p in players {
            for &t in &made {
                let mut unit = ManaUnit::new(t, source);
                if let Some(r) = &restriction {
                    unit = unit.restricted(r.clone());
                }
                if let Some(rider) = keep {
                    unit = unit.with_rider(ManaRider::new(rider));
                }
                if let Some(b) = Self::mana_benefit(&ast) {
                    unit = unit.with_rider(Self::bind_benefit(b, ctx.controller));
                }
                unit.riders.extend(origins.iter().cloned());
                self.play.pools.entry(p).or_default().add(unit);
            }
        }
        Ok(())
    }
}

impl World {
    /// CR 701.35a, 701.43a. Resolve object references while the original
    /// target and binding context exists, then use the regular duration host.
    pub(super) fn action_parts(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        parts: &[fineprint_dsl::ability::StaticEffect],
        duration: &fineprint_dsl::effect::DurationAST,
    ) -> Result<Vec<fineprint_dsl::ability::StaticEffect>, Interrupt> {
        use fineprint_dsl::ability::{RuleKind, StaticEffect, StepId};
        use fineprint_dsl::effect::DurationAST;
        let parts = &super::fixed_refs::card_parts(parts)[..];
        let mut out = Vec::new();
        for part in parts {
            if let StaticEffect::Char(c) = part
                && let Some(change) =
                    crate::layers::statics::SubtypeChange::read(c).map_err(DefinitionError::new)?
            {
                let (kind, names) = change.domain(self.vocabulary);
                let name = super::replacement::text(
                    choices,
                    ctx.controller,
                    ctx.source.ok_or_else(invalid)?,
                    kind,
                    names,
                )?;
                let mut selected = c.clone();
                selected.modification = change.selected(&name);
                out.push(StaticEffect::Char(selected));
                continue;
            }
            if let StaticEffect::Char(c) = part
                && let Some(grants) =
                    crate::layers::statics::split_grants(c).map_err(DefinitionError::new)?
            {
                out.extend(grants.into_iter().map(StaticEffect::Char));
                continue;
            }
            // CR 608.2h, 613.1f. "Gains all activated abilities of target creature": the abilities
            // that it has now, for the duration.
            if let StaticEffect::Char(c) = part
                && let Some(donors) = donors_of(c)
            {
                let ids = interp::select_objects(self, ctx, &donors)
                    .map_err(|_| invalid())?
                    .items;
                let mut given = Vec::new();
                for id in ids {
                    if let Some(card) = self.combat_object(id) {
                        let abilities = &card.characteristics.abilities;
                        crate::layers::statics::collect_activations(id, abilities, &mut given);
                    }
                }
                for one in given {
                    let crate::layers::LayerModification::AddAbility(ability) = one else {
                        continue;
                    };
                    let ability = serde_json::to_value(ability).map_err(|_| invalid())?;
                    let mut own = c.clone();
                    own.modification = fineprint_dsl::ability::Modification::new("ADD_ABILITY");
                    own.modification.params.insert("ability".into(), ability);
                    out.push(StaticEffect::Char(own));
                }
                continue;
            }
            let StaticEffect::Rule(r) = part else {
                let mut part = part.clone();
                if let StaticEffect::Char(c) = &mut part
                    && c.modification.op == "ADD_KEYWORD"
                    && let Some(params) = c.modification.params.get_mut("params")
                {
                    self.fix_keyword_objects(ctx, params);
                }
                out.push(part);
                continue;
            };
            // CR 701.65a. Only the cards still in exile, by their new
            // identities. A later exit and return cannot inherit this grant.
            if matches!(r.kind,RuleKind::AltCostGrant|RuleKind::CastPermission)
                && r.params.get("who").is_some_and(|v|v=="OWNER")
                && r.params.get("from")==Some(&serde_json::json!(["EXILE"]))
                && let Some(ids)=ctx.linked.get("action.airbend.exiled")
                && let Some(raw)=r.params.get("objects")
                && parts.iter().any(|part|matches!(part,StaticEffect::Rule(other) if other.kind!=r.kind && matches!(other.kind,RuleKind::AltCostGrant|RuleKind::CastPermission) && other.params==r.params))
            {
                if r.kind==RuleKind::AltCostGrant{
                    let selector=serde_json::from_value(raw.clone()).map_err(|_|invalid())?;
                    for id in interp::select_objects(self,ctx,&selector).map_err(|_|invalid())?.items{
                        if ids.contains(&interp::Referent::Object(id)) && let Some(record)=self.zones.object(id) && record.zone==ZoneId::Exile{
                            self.play.exiled.insert(id,(record.owner,self.game.turn().turn_number(),"AIRBEND".into()));
                        }
                    }
                }
                continue;
            }
            // CR 611.2, 700.4. Independent of the source after resolution.
            if r.kind == RuleKind::ZoneRule
                && r.params.get("action").is_some_and(|v| {
                    v == "EXILE_IF_DIES" || v == "EXILE_IF_CREATURE_DIES" || v == "EXILE_IF_LEAVES"
                })
            {
                let any_departure = r.params["action"] == "EXILE_IF_LEAVES";
                if !matches!(
                    (any_departure, duration),
                    (true, DurationAST::Permanent) | (false, DurationAST::UntilEndOfTurn)
                ) || r.params.len() != 2
                    || r.cost.is_some()
                    || r.fallback_cost.is_some()
                {
                    return Err(invalid());
                }
                let raw = r.params.get("objects").ok_or_else(invalid)?;
                let objects = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                for id in interp::select_objects(self, ctx, &objects)
                    .map_err(|_| invalid())?
                    .items
                {
                    if self.permanents.get(id).is_some() {
                        if any_departure {
                            // CR 400.7, 614.1. This incarnation has exactly
                            // the same replacement as an unearthed permanent.
                            self.memories
                                .get_mut_or_default(id)
                                .set_choice("unearth.returned", ChoiceValue::Number(1));
                            continue;
                        }
                        self.permanents
                            .set_designation(
                                id,
                                if r.params["action"] == "EXILE_IF_CREATURE_DIES" {
                                    "exileIfCreatureDies"
                                } else {
                                    "exileIfDies"
                                },
                                crate::state::DesignationValue::Flag,
                            )
                            .map_err(|_| invalid())?;
                    }
                }
                continue;
            }
            // A one-step prohibition is consumed even if the usual untap
            // action has no objects. It is independent of exertion and of
            // unrelated untaps outside that action.
            if r.kind == RuleKind::UntapRule
                && let Some(whose) = r.params.get("nextUntap")
            {
                if r.params.get("untaps") != Some(&false.into())
                    || !matches!(duration, DurationAST::Permanent)
                {
                    return Err(invalid());
                }
                let label = match whose.as_str() {
                    Some("OBJECT_CONTROLLER") => "skipUntap".to_owned(),
                    Some("CONTROLLER") => format!("skipUntap:{}", ctx.controller.get()),
                    None => {
                        // CR 611.2a. The target player, unlike "its controller",
                        // remains the same after a change of control.
                        let player: PlayerSelectorAST =
                            serde_json::from_value(whose.clone()).map_err(|_| invalid())?;
                        if !matches!(
                            player,
                            PlayerSelectorAST::Ref(
                                fineprint_dsl::expr::ReferenceAST::Target { .. }
                            )
                        ) {
                            return Err(invalid());
                        }
                        let resolved =
                            interp::resolve_players(self, ctx, &player).map_err(|_| invalid())?;
                        match resolved.items.as_slice() {
                            [] => continue,
                            [p] => format!("skipUntap:{}", p.get()),
                            _ => return Err(invalid()),
                        }
                    }
                    _ => return Err(invalid()),
                };
                // CR 502.3. "During its controller's next two untap steps".
                let steps = match r.params.get(super::rules::UNTAP_STEPS) {
                    None => 1,
                    Some(n) => n
                        .as_i64()
                        .filter(|n| (2..=64).contains(n))
                        .ok_or_else(invalid)?,
                };
                let raw = r.params.get("objects").ok_or_else(invalid)?;
                let objects = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
                for id in interp::select_objects(self, ctx, &objects)
                    .map_err(|_| invalid())?
                    .items
                {
                    if let Some(state) = self.permanents.get(id) {
                        use crate::state::DesignationValue as Mark;
                        let before = match state.designation(&label) {
                            Some(Mark::Int(n)) => *n,
                            _ => 1,
                        };
                        let mark = match steps.max(before) {
                            1 => Mark::Flag,
                            n => Mark::Int(n),
                        };
                        self.permanents
                            .set_designation(id, &label, mark)
                            .map_err(|_| invalid())?;
                    }
                }
                continue;
            }
            let key = match r.kind {
                RuleKind::Prohibition
                    if r.params.get("action").and_then(|a| a.as_str()) == Some("ACTIVATE") =>
                {
                    Some("sources")
                }
                RuleKind::AttackRestriction
                    if matches!(duration, DurationAST::UntilYourNextTurn) =>
                {
                    Some("attackers")
                }
                RuleKind::BlockRestriction
                    if matches!(duration, DurationAST::UntilYourNextTurn) =>
                {
                    Some("blockers")
                }
                RuleKind::UntapRule
                    if r.params.get("untaps") == Some(&false.into())
                        && matches!(duration,DurationAST::Until{step:StepId::Upkeep,whose} if interp::resolve_players(self,ctx,whose).is_ok_and(|p|p.items==[ctx.controller])) =>
                {
                    Some("objects")
                }
                _ => None,
            };
            let Some((key, raw)) = key.and_then(|k| r.params.get(k).map(|v| (k, v))) else {
                out.push(part.clone());
                continue;
            };
            let selector = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
            for id in interp::select_objects(self, ctx, &selector)
                .map_err(|_| invalid())?
                .items
            {
                if key == "objects" {
                    if r.params.get("exert").is_some_and(|v| v == true) {
                        self.exert_permanent(id, ctx.controller, None)?;
                    } else if self.permanents.get(id).is_some() {
                        self.permanents
                            .set_designation(
                                id,
                                &format!("exertedBy:{}", ctx.controller.get()),
                                crate::state::DesignationValue::Flag,
                            )
                            .map_err(|_| invalid())?;
                    }
                    continue;
                }
                let mut single = r.clone();
                single.params.insert(
                    if key == "sources" {
                        "object".into()
                    } else {
                        format!("bound:{key}")
                    },
                    id.get().into(),
                );
                out.push(StaticEffect::Rule(single));
            }
        }
        Ok(out)
    }
}

/// The memory key of the cards that a surveil looks at.
const SURVEILLED: &str = "action.surveil.looked";
/// The action of the rule by which a player may look at more cards.
const SURVEIL_EXTRA: &str = "SURVEIL_EXTRA";

/// The numbers of additional cards that `player` may look at with each surveil.
fn surveil_extras(w: &World, player: PlayerId) -> Vec<i64> {
    w.play
        .rules
        .applying(fineprint_dsl::ability::RuleKind::ZoneRule, player)
        .filter(|e| e.action() == Some(SURVEIL_EXTRA))
        .filter_map(|e| e.modification.params.get("amount")?.as_i64())
        .collect()
}

impl World {
    /// CR 701.25a. How many additional cards `player` chooses to look at.
    fn surveil_more(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        player: PlayerId,
    ) -> Result<i64, Interrupt> {
        let mut more = 0_i64;
        for n in surveil_extras(self, player) {
            if effects::ask_yes_no(choices, ctx, player, "CR 701.25a")? {
                more = more.saturating_add(n);
            }
        }
        Ok(more)
    }

    /// CR 701.25a. The step of a surveil that puts cards into the graveyard, if it now has more
    /// cards to choose from than it says.
    fn wider_surveil(
        &self,
        ctx: &EvalContext,
        i: &fineprint_dsl::effect::Instruction,
    ) -> Option<fineprint_dsl::effect::Instruction> {
        use fineprint_dsl::expr::{PredicateAST, ReferenceAST, ValueExpressionAST};
        let mut step = i.clone();
        let fineprint_dsl::effect::Instruction::Move {
            objects: ObjectSelectorAST::Filter(filter),
            choice: Some(choice),
            ..
        } = &mut step
        else {
            return None;
        };
        let Some(PredicateAST::SameAs {
            reference: ReferenceAST::Remembered { key },
        }) = filter.predicate.as_deref()
        else {
            return None;
        };
        let looked = i64::try_from(ctx.linked.get(key)?.len()).ok()?;
        let Some(ValueExpressionAST::Literal(most)) = &mut choice.max else {
            return None;
        };
        if key != SURVEILLED || *most >= looked || surveil_extras(self, ctx.controller).is_empty() {
            return None;
        }
        *most = looked;
        Some(step)
    }

    /// CR 614.6, 701.22. The first instruction of a scry, with the number of cards that
    /// replacement effects make of it: none if something else happened instead.
    pub(super) fn replaced_scry(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &fineprint_dsl::effect::Instruction,
    ) -> Result<Option<fineprint_dsl::effect::Instruction>, Interrupt> {
        use fineprint_dsl::effect::{Instruction, RememberSource};
        use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
        let mut step = i.clone();
        let Instruction::Remember {
            key,
            source: RememberSource::Objects(ObjectSelectorAST::Filter(filter)),
            ..
        } = &mut step
        else {
            return Ok(None);
        };
        if key == SURVEILLED {
            let (Some(count), Some(PredicateAST::OwnedBy { player })) =
                (&filter.count, filter.predicate.as_deref())
            else {
                return Ok(None);
            };
            let n = interp::eval_value(self, ctx, count).map_err(broken)?;
            let who = interp::resolve_players(self, ctx, player)
                .map_err(broken)?
                .items;
            // CR 701.25c. A surveil of no cards is no event.
            let ([player], 1..) = (who.as_slice(), n) else {
                return Ok(None);
            };
            let more = self.surveil_more(choices, ctx, *player)?;
            if more == 0 {
                return Ok(None);
            }
            filter.count = Some(Box::new(ValueExpressionAST::Literal(
                n.saturating_add(more),
            )));
            return Ok(Some(step));
        }
        if key != "action.scry.looked" {
            return Ok(None);
        }
        self.play.hooks.scry_replaced = false;
        let (Some(count), Some(PredicateAST::OwnedBy { player })) =
            (&filter.count, filter.predicate.as_deref())
        else {
            return Ok(None);
        };
        let n = interp::eval_value(self, ctx, count).map_err(broken)?;
        let who = interp::resolve_players(self, ctx, player)
            .map_err(broken)?
            .items;
        // CR 701.22b. A scry of no cards is no event.
        let ([player], 1..) = (who.as_slice(), n) else {
            return Ok(None);
        };
        let left = self.scry_instead(choices, *player, n)?;
        if left == Some(n) {
            return Ok(None);
        }
        self.play.hooks.scry_replaced = left.is_none();
        filter.count = Some(Box::new(ValueExpressionAST::Literal(left.unwrap_or(0))));
        Ok(Some(step))
    }

    /// CR 701.22a. How many cards were put on the bottom of a library since `mark`.
    fn put_on_bottom_since(&self, mark: u64) -> i64 {
        let batches = self.events.log().batches_since(mark).into_iter();
        let lowered = batches.flat_map(|batch| &batch.events).filter(|entry| {
            matches!(entry.instance.event(), GameEvent::ZoneChange { request, .. }
                if request.to == ZoneKind::Library
                    && request.position == crate::zones::Position::Bottom)
                && matches!(entry.outcome, crate::events::Outcome::ZoneChange(_))
        });
        i64::try_from(lowered.count()).unwrap_or(i64::MAX)
    }

    // CR 400.7, 701.65a, 701.70a. Capture card identities immediately
    // before the move and link only the objects created in the expected zone.
    pub(super) fn zone_action(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &fineprint_dsl::effect::Instruction,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::effect::{Instruction, MemoryStore};
        use fineprint_dsl::expr::{ReferenceAST, ValueExpressionAST, Zone};
        let wider = self.wider_surveil(ctx, i);
        let i = wider.as_ref().unwrap_or(i);
        // CR 701.22d, 701.25d: the closing reorder completes the macro,
        // including when every examined card has already moved. Detect only
        // after all ordering choices succeed. Ordinary reorders are silent.
        if let Instruction::PutOnTopOrBottom {
            objects: ObjectSelectorAST::Filter(filter),
            player,
            ..
        } = i
            && let Some(fineprint_dsl::expr::PredicateAST::SameAs {
                reference: ReferenceAST::Remembered { key },
            }) = filter.predicate.as_deref()
        {
            use fineprint_dsl::ability::EventKind;
            let kind = match key.as_str() {
                "action.scry.looked" => EventKind::Scry,
                "action.surveil.looked" => EventKind::Surveil,
                _ => return effects::execute_zone_instruction(self, choices, ctx, i),
            };
            let viewers = interp::resolve_players(self, ctx, player)
                .map_err(broken)?
                .items;
            let looked = ctx.linked.get(key).map_or(0, Vec::len);
            let mark = self.events.log().len() as u64;
            effects::execute_zone_instruction(self, choices, ctx, i)?;
            let lowered = self.put_on_bottom_since(mark);
            if kind == EventKind::Surveil
                && let Some(cards) = ctx.linked.get(key)
            {
                self.record_surveilled(cards);
            }
            if kind == EventKind::Scry && std::mem::take(&mut self.play.hooks.scry_replaced) {
                return Ok(());
            }
            self.record_looks(&viewers, kind == EventKind::Surveil)?;
            let amount = crate::triggers::EventField::Value(
                fineprint_dsl::ability::FilterValue::Int(i64::try_from(looked).unwrap_or(i64::MAX)),
            );
            let events = viewers
                .into_iter()
                .map(|p| {
                    crate::triggers::TriggerEvent::new(vec![kind])
                        .with_player(p)
                        .with_field("amount", amount.clone())
                        .with_field(
                            "toBottom",
                            crate::triggers::EventField::Value(
                                fineprint_dsl::ability::FilterValue::Int(lowered),
                            ),
                        )
                })
                .collect::<Vec<_>>();
            return self.detect_events(&events);
        }
        // CR 701.62. The last step of manifesting dread, even if no card is left to move.
        if let Instruction::Move {
            objects: ObjectSelectorAST::Filter(filter),
            ..
        } = i
            && let Some(fineprint_dsl::expr::PredicateAST::SameAs {
                reference: ReferenceAST::Remembered { key },
            }) = filter.predicate.as_deref()
            && key == "action.manifestDread.looked"
        {
            use crate::triggers::{EventField, TriggerEvent};
            let graves = |w: &World| -> Vec<ObjectId> {
                let players = w.zones.players().into_iter();
                players
                    .flat_map(|p| w.zones.contents(ZoneId::Graveyard(p)))
                    .collect()
            };
            let before = graves(self);
            effects::execute_zone_instruction(self, choices, ctx, i)?;
            let mut put = graves(self);
            put.retain(|id| !before.contains(id));
            let kind = fineprint_dsl::ability::EventKind::ManifestedDread;
            return self.detect_events(&[TriggerEvent::new(vec![kind])
                .with_player(ctx.controller)
                .with_field("cards", EventField::Objects(put))]);
        }
        // CR 607.2a. The cards that the search exiles are linked to its source.
        if let Instruction::SearchLibrary {
            link_id: Some(link),
            ..
        } = i
        {
            let before = self.zones.contents(ZoneId::Exile);
            effects::execute_zone_instruction(self, choices, ctx, i)?;
            let mut moved = self.zones.contents(ZoneId::Exile);
            moved.retain(|id| !before.contains(id));
            if moved.is_empty() {
                return Ok(());
            }
            effects::FlowHost::remember(
                self,
                ctx.source,
                link,
                MemoryStore::Linked,
                effects::Remembered::Objects(moved),
            )
            .map_err(Interrupt::Error)?;
            if let Some(source) = ctx.source.filter(|id| self.permanents.get(*id).is_some()) {
                self.refresh_statics(&[source])?;
            }
            return Ok(());
        }
        let (key, old, to) = match i {
            Instruction::Move {
                objects: ObjectSelectorAST::Ref(ReferenceAST::Remembered { key }),
                to_zone: Zone::Battlefield,
                ..
            } if key.starts_with("action.entered.") => {
                let objects = ctx
                    .linked
                    .get(key)
                    .into_iter()
                    .flatten()
                    .filter_map(|r| match r {
                        interp::Referent::Object(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                (key.as_str(), objects, ZoneKind::Battlefield)
            }
            Instruction::Move {
                objects: ObjectSelectorAST::Ref(ReferenceAST::Remembered { key }),
                to_zone: Zone::Exile,
                ..
            }
            | Instruction::ExileUntil {
                objects: ObjectSelectorAST::Ref(ReferenceAST::Remembered { key }),
                face_down: None | Some(false),
                ..
            } if key == "action.airbend.exiled"
                || key.starts_with("action.impulse.exiled.")
                || key.starts_with("action.reentry.exiled.")
                || key.starts_with("action.linked.selection.") =>
            {
                let objs = ctx
                    .linked
                    .get(key)
                    .into_iter()
                    .flatten()
                    .filter_map(|r| match r {
                        interp::Referent::Object(o) => Some(*o),
                        _ => None,
                    })
                    .collect();
                (key.as_str(), objs, ZoneKind::Exile)
            }
            Instruction::Discard {
                count: ValueExpressionAST::Memory(k),
                ..
            } if k == "action.recruit.count" => (
                "action.recruit.discarded",
                self.zones.contents(ZoneId::Hand(ctx.controller)),
                ZoneKind::Graveyard,
            ),
            _ => return effects::execute_zone_instruction(self, choices, ctx, i),
        };
        let cards: Vec<_> = old
            .into_iter()
            .filter_map(|id| self.zones.object(id).map(|o| (id, o.card)))
            .collect();
        effects::execute_zone_instruction(self, choices, ctx, i)?;
        let mut moved: Vec<_> = cards
            .into_iter()
            .filter_map(|(old, card)| {
                self.zones.object_of_card(card).filter(|&new| {
                    old != new && self.zones.object(new).is_some_and(|o| o.zone.kind() == to)
                })
            })
            .collect();
        moved.sort_unstable();
        moved.dedup();
        // CR 607.2a, 607.3. Store all successful exiles on this source
        // incarnation. A replacement to another zone creates no link.
        if let Some(id) = key.strip_prefix("action.linked.selection.") {
            if moved.is_empty() {
                return Ok(());
            }
            effects::FlowHost::remember(
                self,
                ctx.source,
                &format!("action.linked.exiled.{id}"),
                MemoryStore::Linked,
                effects::Remembered::Objects(moved),
            )
            .map_err(Interrupt::Error)?;
            // The zone change preceded link creation. Rebuild only
            // after the new generation became available to its donor.
            if let Some(source) = ctx.source.filter(|id| self.permanents.get(*id).is_some()) {
                self.refresh_statics(&[source])?;
            }
            return Ok(());
        }
        effects::FlowHost::remember(
            self,
            ctx.source,
            key,
            MemoryStore::Memory,
            effects::Remembered::Objects(moved),
        )
        .map_err(Interrupt::Error)
    }
}

#[test]
fn req_dsl_015_learn_outside_format_policy() {
    assert!(!World::lessons_allowed(&crate::format::leader()));
    assert!(!World::lessons_allowed(&crate::format::short_leader()));
    assert!(World::lessons_allowed(
        &crate::format::community::spell_leader()
    ));
}
