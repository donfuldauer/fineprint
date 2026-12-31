// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What is chosen for a permanent and kept in its Memory: players, a number, a word, an object,
//! colors, types and names (CR 607.2d, 614.12a, 614.12c). The choice is made as the permanent
//! enters, transforms, becomes attached or is turned face up, or by one of its abilities
//! (`native.choice.store`). [`fault`] tells registration what play can't ask (REQ-ING-008).
use super::*;
use crate::choice::{
    ChoiceReason, ChoiceResponse, ChoiceValue as Answer, Generated, ResolvedCandidates,
    ResolvedChoice, generate_request,
};
use crate::effects::EffectHost;
use crate::interp::{self, EvalContext, InterpEnv};
use crate::memory::ChoiceValue as Stored;
use fineprint_dsl::ability::{EventKind, EventSubject, ReplacementAbilityAST, ReplacementOp};
use fineprint_dsl::card::AbilityAST;
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, ReferenceAST, ValueExpressionAST, Zone,
};
use std::collections::BTreeSet;

/// The key of a choice, its value, and the player who alone knows it if it was made in secret.
pub(super) type Kept = (String, Stored, Option<PlayerId>);

/// Whether the choice `spec` stored under `store` has a shape that only this module asks as a
/// permanent enters. The plain choices of one color, type or name have their own readers.
pub(super) fn keeps(spec: &ChoiceSpec, store: &str) -> bool {
    let own = PlayerSelectorAST::Ref(ReferenceAST::Controller);
    match (spec.kind, store) {
        (ChoiceKind::Player, "chosenPlayer")
        | (ChoiceKind::Number, "chosenNumber")
        | (ChoiceKind::Mode, "chosenWord")
        | (ChoiceKind::Objects, "chosenObject") => true,
        (ChoiceKind::Color, "chosenColor") | (ChoiceKind::CreatureType, "chosenType") => {
            spec.max.is_some() || spec.chooser != own
        }
        (ChoiceKind::CardName, "chosenName") => {
            named_objects(spec).is_some() || spec.chooser != own
        }
        (ChoiceKind::CardType, "chosenType") => {
            matches!(spec.candidates, Some(ChoiceCandidates::Selector(_)))
        }
        // CR 607.2d. The name that a second player chooses.
        (ChoiceKind::CardName, "chosenName2") => true,
        _ => false,
    }
}

/// The objects among whose names one is chosen. Cards in a hand are revealed for it.
fn named_objects(spec: &ChoiceSpec) -> Option<&ObjectSelectorAST> {
    match &spec.candidates {
        Some(ChoiceCandidates::Selector(s @ ObjectSelectorAST::Filter(f))) => f
            .zones
            .as_ref()
            .is_some_and(|zones| {
                zones.iter().all(|z| {
                    matches!(
                        z,
                        Zone::Battlefield | Zone::Graveyard | Zone::Exile | Zone::Hand
                    )
                })
            })
            .then_some(s),
        _ => None,
    }
}

/// How many are chosen, one or two; `None` for any other number.
fn how_many(spec: &ChoiceSpec) -> Option<usize> {
    let count = |v: &Option<ValueExpressionAST>| match v {
        None => Some(None),
        Some(ValueExpressionAST::Literal(n @ 1..=2)) => Some(Some(*n)),
        Some(_) => None,
    };
    let (min, max) = (count(&spec.min)?, count(&spec.max)?);
    let n = max.unwrap_or(1);
    (min.is_none_or(|m| m == n) && spec.up_to != Some(true))
        .then(|| usize::try_from(n).unwrap_or(1))
}

/// The least and the greatest number of colors chosen among those of the objects of `spec`.
fn among_colors(spec: &ChoiceSpec) -> Option<(i64, i64)> {
    let literal = |v: &Option<ValueExpressionAST>, none: i64| match v {
        None => Some(none),
        Some(ValueExpressionAST::Literal(n)) => Some(*n),
        Some(_) => None,
    };
    let max = literal(&spec.max, 1)?;
    let up_to = spec.up_to == Some(true);
    let min = literal(&spec.min, if up_to { 0 } else { max })?;
    ((1..=2).contains(&max) && (0..=max).contains(&min)).then_some((min, max))
}

/// REQ-ING-008. Why play can't make the choice `spec` and keep it under `store`, if it can't.
pub(super) fn fault(spec: &ChoiceSpec, store: &str) -> Option<&'static str> {
    let random = spec.random == Some(true);
    if spec.reveal_to.is_some() {
        return Some("a kept choice is public or hidden, never revealed to some");
    }
    if random && spec.hidden == Some(true) {
        return Some("nobody knows a hidden random choice");
    }
    let players = matches!(spec.chooser, PlayerSelectorAST::Ref(_));
    if !players {
        return Some("the chooser of a kept choice is a reference");
    }
    let one = how_many(spec) == Some(1);
    let words = match &spec.candidates {
        None => true,
        Some(ChoiceCandidates::Enum(_)) => true,
        Some(_) => false,
    };
    let readable = match (spec.kind, store) {
        (ChoiceKind::Player, "chosenPlayer") => {
            matches!(spec.candidates, Some(ChoiceCandidates::Players(_)))
                && how_many(spec).is_some()
        }
        (ChoiceKind::Number, "chosenNumber") => {
            spec.candidates.is_none() && spec.up_to != Some(true) && (!random || spec.max.is_some())
        }
        (ChoiceKind::Mode, "chosenWord") => {
            matches!(&spec.candidates, Some(ChoiceCandidates::Enum(list)) if list.len() > 1) && one
        }
        (ChoiceKind::Objects, "chosenObject") => {
            matches!(spec.candidates, Some(ChoiceCandidates::Selector(_)))
                && spec.hidden != Some(true)
                && matches!(spec.max, None | Some(ValueExpressionAST::Literal(1)))
                && matches!(spec.min, None | Some(ValueExpressionAST::Literal(0 | 1)))
        }
        (ChoiceKind::Color, "chosenColor") => {
            let color = |v: &String| {
                fineprint_dsl::mana::Color::ALL
                    .iter()
                    .any(|c| *v == c.letter().to_string())
            };
            if let Some(ChoiceCandidates::Selector(_)) = &spec.candidates {
                return (random || spec.hidden == Some(true) || among_colors(spec).is_none())
                    .then_some("one or up to two colors are chosen among objects, in the open");
            }
            let listed = match &spec.candidates {
                Some(ChoiceCandidates::Enum(list)) => list.iter().all(color),
                other => other.is_none(),
            };
            listed && !random && how_many(spec).is_some()
        }
        (ChoiceKind::CreatureType, "chosenType") => words && !random && how_many(spec).is_some(),
        (ChoiceKind::CardType, "chosenType") => {
            let among = matches!(
                spec.candidates,
                Some(ChoiceCandidates::Selector(ObjectSelectorAST::Filter(_)))
            );
            (words || among) && !random && one
        }
        (ChoiceKind::CardName, "chosenName" | "chosenName2") => {
            (named_objects(spec).is_some()
                || spec.candidates.is_none()
                || spec.card_name_type().is_some())
                && !random
                && spec.min.is_none()
                && spec.max.is_none()
                && spec.up_to.is_none()
        }
        _ => return Some("no ability reads this kind of choice under this name"),
    };
    (!readable).then_some("this shape of a kept choice isn't supported")
}

/// CR 614.1e. Whether play carries out `a` as its own permanent transforms, converts, becomes
/// attached or is turned face up ([`World::as_becomes`]): choices to keep and instructions.
pub(super) fn settles(a: &ReplacementAbilityAST) -> bool {
    matches!(
        a.matcher.event,
        EventKind::Transformed
            | EventKind::Converted
            | EventKind::Attached
            | EventKind::TurnedFaceUp
    ) && matches!(
        a.matcher.affected,
        EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
    ) && a.optional != Some(true)
        && !super::replacement::has_limited_uses(a)
        && a.matcher.filters.as_ref().is_none_or(|f| f.is_empty())
        && !a.replace_with.is_empty()
        && a.replace_with.iter().all(|op| match op {
            ReplacementOp::Choose { choice, store } => fault(choice, store).is_none(),
            ReplacementOp::Instead { instructions } => !instructions.is_empty(),
            _ => false,
        })
}

impl World {
    /// The player that was chosen for `source` under `key` (CR 607.2d).
    pub(super) fn kept_player(&self, source: ObjectId, key: &str) -> Option<PlayerId> {
        match InterpEnv::memory(self, source)?.choice(key)? {
            Stored::Player(p) => Some(*p),
            _ => None,
        }
    }

    /// Keeps `chosen` for `id`.
    pub(super) fn keep(&mut self, id: ObjectId, chosen: &[Kept]) {
        for (key, value, secret) in chosen {
            let memory = self.memories.get_mut_or_default(id);
            match secret {
                Some(p) => memory.set_private_choice(key, value.clone(), [*p].into()),
                None => memory.set_choice(key, value.clone()),
            }
        }
    }

    /// CR 607.2d, 614.12a. Makes the choice `spec` for the source of `ctx`, whose controller is the
    /// one of `ctx`. `before` is the world that a created token doesn't know yet, `entering` the
    /// object that isn't there to be chosen. The result is empty if nothing can be chosen.
    pub(super) fn kept_choice(
        &mut self,
        c: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        (spec, store): (&ChoiceSpec, &str),
        before: Option<&World>,
        entering: Option<ObjectId>,
    ) -> Result<Vec<Kept>, Interrupt> {
        if let Some(why) = fault(spec, store) {
            return Err(unsupported(why));
        }
        let Some(chooser) = self.kept_chooser(c, ctx, spec)? else {
            return Ok(vec![]);
        };
        let secret = (spec.hidden == Some(true)).then_some(chooser);
        let count = how_many(spec).unwrap_or(1);
        let values: Vec<Stored> = match spec.kind {
            ChoiceKind::Player => {
                let Some(ChoiceCandidates::Players(players)) = &spec.candidates else {
                    return Err(unsupported("a chosen player needs candidates"));
                };
                let mut left = interp::resolve_players(self, ctx, players)
                    .map_err(|e| failure(e.to_string()))?
                    .items;
                left.sort_unstable();
                left.dedup();
                let mut out = vec![];
                for _ in 0..count {
                    let player = match left.as_slice() {
                        [] => break,
                        [only] => *only,
                        _ => {
                            let domain = ResolvedCandidates::Players(left.clone());
                            match self.ask_kept(c, ctx, spec, (chooser, domain, 1, 1))? {
                                None => left[self.kept_index(left.len())],
                                Some(ChoiceResponse::SubmitPlayer { player })
                                    if left.contains(&player) =>
                                {
                                    player
                                }
                                Some(_) => return Err(failure("expected a player".into())),
                            }
                        }
                    };
                    left.retain(|p| *p != player);
                    out.push(Stored::Player(player));
                }
                out
            }
            ChoiceKind::Number => {
                let bound = |v: &Option<ValueExpressionAST>, none: i64| match v {
                    None => Ok(none),
                    Some(v) => interp::eval_value(self, ctx, v)
                        .map(|n| n.max(0))
                        .map_err(|e| failure(e.to_string())),
                };
                let min = bound(&spec.min, 0)?;
                let max = bound(&spec.max, i64::MAX)?.max(min);
                let number = if min == max {
                    min
                } else {
                    let domain = ResolvedCandidates::None;
                    let range = (chooser, domain, min.unsigned_abs(), max.unsigned_abs());
                    match self.ask_kept(c, ctx, spec, range)? {
                        None => {
                            let span = max.saturating_sub(min).saturating_add(1);
                            let i = self.random_below(span.unsigned_abs());
                            min.saturating_add(i64::try_from(i).unwrap_or(0)).min(max)
                        }
                        Some(ChoiceResponse::SubmitChoiceValue {
                            value: Answer::Number(n),
                        }) if (min..=max).contains(&n) => n,
                        Some(_) => return Err(failure("expected a number".into())),
                    }
                };
                vec![Stored::Number(number)]
            }
            ChoiceKind::Mode => {
                let Some(ChoiceCandidates::Enum(list)) = &spec.candidates else {
                    return Err(unsupported("a chosen word needs a list"));
                };
                let domain = ResolvedCandidates::Strings(list.clone());
                let index = match self.ask_kept(c, ctx, spec, (chooser, domain, 1, 1))? {
                    None => self.kept_index(list.len()),
                    Some(ChoiceResponse::SelectModes { modes }) if modes.len() == 1 => {
                        usize::try_from(modes[0]).unwrap_or(usize::MAX)
                    }
                    Some(_) => return Err(failure("expected one word".into())),
                };
                let word = list
                    .get(index)
                    .ok_or_else(|| failure("unknown word".into()))?;
                vec![Stored::Anchor(word.clone())]
            }
            ChoiceKind::Objects => {
                let Some(ChoiceCandidates::Selector(selector)) = &spec.candidates else {
                    return Err(unsupported("a chosen object needs candidates"));
                };
                let mut candidates = interp::select_objects(before.unwrap_or(self), ctx, selector)
                    .map_err(|e| failure(e.to_string()))?
                    .items;
                // CR 614.12. The permanent itself isn't there yet.
                candidates.retain(|id| Some(*id) != entering && self.zones.object(*id).is_some());
                let least = match spec.min {
                    Some(ValueExpressionAST::Literal(0)) => 0,
                    _ => usize::from(spec.up_to != Some(true)),
                };
                let choice = crate::effects::ObjectChoice {
                    spec: Some(spec),
                    default_chooser: chooser,
                    candidates,
                    min: least,
                    max: 1,
                    cr: KEPT,
                };
                crate::effects::choose_objects(self, c, ctx, choice)?
                    .into_iter()
                    .map(Stored::Object)
                    .collect()
            }
            ChoiceKind::CardName if let Some(selector) = named_objects(spec) => {
                if matches!(selector, ObjectSelectorAST::Filter(f)
                    if f.zones.as_ref().is_some_and(|z| z.contains(&Zone::Hand)))
                {
                    // CR 701.20a. No name of a hidden card is offered.
                    let reveal = fineprint_dsl::effect::Instruction::Reveal {
                        objects: selector.clone(),
                        to: None,
                        choice: None,
                    };
                    self.instruction(c, ctx, &reveal)?;
                }
                let env = before.unwrap_or(self);
                let ids = interp::select_objects(env, ctx, selector)
                    .map_err(|e| failure(e.to_string()))?
                    .items;
                let names: BTreeSet<String> = ids
                    .into_iter()
                    .filter(|id| Some(*id) != entering)
                    .filter_map(|id| InterpEnv::object(env, id))
                    // REQ-CORE-004. The name of a face-down card is hidden.
                    .filter(|o| !o.face_down)
                    .flat_map(|o| o.characteristics.names)
                    .filter(|name| !name.is_empty())
                    .collect();
                if names.is_empty() {
                    return Ok(vec![]);
                }
                let source = ctx.source.ok_or_else(|| failure("no source".into()))?;
                let names = names.into_iter().collect();
                let name = super::replacement::text(c, chooser, source, "CARD_NAME", names)?;
                vec![Stored::CardName(name)]
            }
            // CR 702.167c, 205.2a. A card type that at least two of the objects have.
            ChoiceKind::CardType
                if let Some(ChoiceCandidates::Selector(among)) = &spec.candidates =>
            {
                let env = before.unwrap_or(self);
                let ids = interp::select_objects(env, ctx, among)
                    .map_err(|e| failure(e.to_string()))?
                    .items;
                let mut found: std::collections::BTreeMap<String, usize> =
                    std::collections::BTreeMap::new();
                for id in ids.into_iter().filter(|id| Some(*id) != entering) {
                    let Some(view) = InterpEnv::object(env, id).filter(|o| !o.face_down) else {
                        continue;
                    };
                    for kind in view.characteristics.card_types {
                        *found.entry(kind).or_default() += 1;
                    }
                }
                let shared: Vec<String> = (found.into_iter())
                    .filter(|(_, n)| *n > 1)
                    .map(|(kind, _)| kind)
                    .collect();
                if shared.is_empty() {
                    return Ok(vec![]);
                }
                let source = ctx.source.ok_or_else(|| failure("no source".into()))?;
                let kind = super::replacement::text(c, chooser, source, "CARD_TYPE", shared)?;
                vec![Stored::CardType(kind)]
            }
            ChoiceKind::Color if let Some(ChoiceCandidates::Selector(among)) = &spec.candidates => {
                let (min, max) = among_colors(spec).unwrap_or((0, 1));
                let env = before.unwrap_or(self);
                let ids = interp::select_objects(env, ctx, among)
                    .map_err(|e| failure(e.to_string()))?
                    .items;
                let views: Vec<_> = ids
                    .into_iter()
                    .filter(|id| Some(*id) != entering)
                    .filter_map(|id| InterpEnv::object(env, id))
                    .collect();
                let mut left: Vec<String> = fineprint_dsl::mana::Color::ALL
                    .into_iter()
                    .filter(|color| {
                        let letter = color.letter().to_string();
                        let bit = interp::color_bit(&letter).unwrap_or(0);
                        views
                            .iter()
                            .any(|o| o.characteristics.colors.bits() & bit != 0)
                    })
                    .map(|color| color.letter().to_string())
                    .collect();
                let source = ctx.source.ok_or_else(|| failure("no source".into()))?;
                let mut out = vec![];
                for n in 0..max {
                    if left.is_empty() {
                        break;
                    }
                    let mut words = left.clone();
                    if n >= min {
                        words.insert(0, "NONE".into());
                    }
                    // REQ-CORE-004. What is offered tells which colors a hidden hand has.
                    let word =
                        super::replacement::private_text(c, chooser, source, "COLOR", words)?;
                    if word == "NONE" {
                        break;
                    }
                    left.retain(|color| *color != word);
                    out.push(Stored::Color(word));
                }
                out
            }
            ChoiceKind::Color
            | ChoiceKind::CreatureType
            | ChoiceKind::CardType
            | ChoiceKind::CardName => self.kept_words(c, ctx, spec, chooser, count)?,
            _ => return Err(unsupported("this kind of kept choice")),
        };
        Ok(values
            .into_iter()
            .zip([store.to_owned(), format!("{store}2")])
            .map(|(value, key)| (key, value, secret))
            .collect())
    }

    /// One or two different words of the domain of `spec`.
    fn kept_words(
        &mut self,
        c: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        spec: &ChoiceSpec,
        chooser: PlayerId,
        count: usize,
    ) -> Result<Vec<Stored>, Interrupt> {
        let stored = match spec.kind {
            ChoiceKind::Color => Stored::Color,
            ChoiceKind::CreatureType => Stored::CreatureType,
            ChoiceKind::CardType => Stored::CardType,
            _ => Stored::CardName,
        };
        let mut one = spec.clone();
        (one.min, one.max) = (None, None);
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let word = crate::effects::choose_word(self, c, ctx, &one, chooser)?;
            if i + 1 < count {
                let all: Vec<String> = match (&one.candidates, spec.kind) {
                    (Some(ChoiceCandidates::Enum(list)), _) => list.clone(),
                    (_, ChoiceKind::Color) => fineprint_dsl::mana::Color::ALL
                        .into_iter()
                        .map(|color| color.letter().to_string())
                        .collect(),
                    _ => crate::effects::FlowHost::resolution_words(self, spec.kind),
                };
                let left: Vec<String> = all.into_iter().filter(|w| *w != word).collect();
                out.push(stored(word));
                if left.is_empty() {
                    break;
                }
                one.candidates = Some(ChoiceCandidates::Enum(left));
            } else {
                out.push(stored(word));
            }
        }
        Ok(out)
    }

    /// The player who makes the choice `spec`. The controller decides which of several does.
    fn kept_chooser(
        &mut self,
        c: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        spec: &ChoiceSpec,
    ) -> Result<Option<PlayerId>, Interrupt> {
        let mut players = interp::resolve_players(self, ctx, &spec.chooser)
            .map_err(|e| failure(e.to_string()))?
            .items;
        players.sort_unstable();
        players.dedup();
        if players.len() < 2 {
            return Ok(players.first().copied());
        }
        let ask = ChoiceSpec::new(
            PlayerSelectorAST::Ref(ReferenceAST::Controller),
            ChoiceKind::Player,
        );
        let domain = ResolvedCandidates::Players(players.clone());
        match self.ask_kept(c, ctx, &ask, (ctx.controller, domain, 1, 1))? {
            Some(ChoiceResponse::SubmitPlayer { player }) if players.contains(&player) => {
                Ok(Some(player))
            }
            _ => Err(failure("expected a player".into())),
        }
    }

    fn kept_index(&mut self, n: usize) -> usize {
        let i = self.random_below(u64::try_from(n).unwrap_or(1));
        usize::try_from(i).unwrap_or(0).min(n.saturating_sub(1))
    }

    /// The answer to the choice `spec`, or `None` if it is made at random (R3).
    fn ask_kept(
        &mut self,
        c: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        spec: &ChoiceSpec,
        (chooser, candidates, min, max): (PlayerId, ResolvedCandidates, u64, u64),
    ) -> Result<Option<ChoiceResponse>, Interrupt> {
        let resolved = ResolvedChoice {
            chooser,
            candidates,
            min,
            max,
            reveal_to: vec![],
            division: None,
            default: None,
            reason: ChoiceReason {
                cr: KEPT.into(),
                source: ctx.source,
            },
        };
        match generate_request(c.next_request_id(), spec, resolved)? {
            Generated::Random => Ok(None),
            Generated::Ask(request) => c.ask(request).map(Some),
        }
    }

    /// CR 614.1e. What the abilities of `id` do as it transforms, converts, becomes attached or is
    /// turned face up, `event`, which has just happened: see [`settles`].
    pub(super) fn as_becomes(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        event: EventKind,
    ) -> Result<(), Interrupt> {
        let Some(view) = InterpEnv::object(self, id).filter(|v| !v.face_down) else {
            return Ok(());
        };
        let controller = view.controller.unwrap_or(view.owner);
        for ability in &view.characteristics.abilities {
            let AbilityAST::Replacement(a) = ability else {
                continue;
            };
            if a.matcher.event != event || !settles(a) {
                continue;
            }
            let ctx = self.linked_context(controller, id);
            if let Some(condition) = &a.base.condition
                && interp::eval_predicate_object(self, &ctx, condition, &view) != Ok(true)
            {
                continue;
            }
            for op in &a.replace_with {
                match op {
                    ReplacementOp::Choose { choice, store } => {
                        let chosen =
                            self.kept_choice(c, &ctx, (choice, store.as_str()), None, None)?;
                        self.keep(id, &chosen);
                    }
                    ReplacementOp::Instead { instructions } => {
                        let ctx = self.linked_context(controller, id);
                        self.perform_replacement(c, ctx, &a.base.ability_id, instructions)?;
                    }
                    _ => {}
                }
                if self.zones.object(id).is_none() {
                    return Ok(());
                }
            }
            // CR 607.2d. The linked static abilities read the choice as they are compiled.
            self.refresh_statics(&[id])?;
        }
        Ok(())
    }
}

/// The rule that the questions cite.
const KEPT: &str = "CR 614.12a";
