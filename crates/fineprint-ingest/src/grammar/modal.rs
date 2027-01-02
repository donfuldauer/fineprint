// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Group modal text and preserve additional costs alongside the typed mode AST.
use super::{
    activated,
    semantic::{Core, Rule, Targets, quantity},
    trigger,
};
use crate::tokenize::{AbilityKind, TokenizedAbility, TokenizedFace, render_tokens};
use fineprint_dsl::{
    ability::{AbilityAST, CostAST},
    vocab::RulesVocabulary,
};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Another wording of one mode, if there is one.
type Reading<'a> = &'a dyn Fn(&String) -> Option<String>;

// The tokenizer groups choose headers. Spree has no "choose" word after
// reminder removal, so join its following bullet lines before keyword binding.
pub(super) fn group_spree(face: &mut TokenizedFace) {
    let mut lines = std::mem::take(&mut face.abilities).into_iter().peekable();
    while let Some(mut header) = lines.next() {
        if header.body.text.eq_ignore_ascii_case("spree")
            && matches!(header.kind, AbilityKind::Plain)
        {
            let mut modes = vec![];
            while lines.peek().is_some_and(|next| {
                next.section == header.section
                    && (next.body.text.starts_with('•') || next.body.text.starts_with("+ "))
                    && matches!(next.kind, AbilityKind::Plain)
            }) {
                let Some(next) = lines.next() else { break };
                header.original.push('\n');
                header.original.push_str(&next.original);
                modes.push(next.body);
            }
            header.kind = AbilityKind::Modal { modes };
        }
        face.abilities.push(header);
    }
}

fn counter_test(test: &Value) -> bool {
    test["pred"] == "HAS_COUNTER" || test["op"] == "NOT" && counter_test(&test["condition"])
}

/// A test of the permanent that `reference` names, for a duration (CR 611.2b).
fn test_of(reference: &Value, test: &Value) -> Option<Value> {
    let mut same = json!({"pred":"SAME_AS"});
    same.as_object_mut()?.extend(reference.as_object()?.clone());
    Some(
        json!({"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":{"zones":["BATTLEFIELD"],
        "op":"AND","conditions":[same, test]}},"rhs":{"LITERAL":0}}),
    )
}

/// The predicate of a duration about the source itself, if `own`. The predicate is evaluated for a
/// player, so a test of counters has to name its permanent. [`bind_lasting_tests`] does it for "it".
pub(super) fn lasting_test(test: Value, own: bool) -> Value {
    if own && counter_test(&test) {
        test_of(&json!({"ref":"SELF"}), &test).unwrap_or(test)
    } else {
        test
    }
}

/// CR 113.7a, 701.6a. An ability of an artifact is countered, then "that artifact" is destroyed.
/// The slot names the ability, so an instruction that is only possible with its source
/// needs the source that the counter action remembers. `None` if nothing before it does so.
fn bind_countered_sources(node: &mut Value) -> Option<()> {
    const KEY: &str = "countered";
    fn used(node: &mut Value, slot: &Value, countered: bool) -> Option<()> {
        match node {
            Value::Object(fields) => {
                let here = matches!(
                    fields.get("op").and_then(Value::as_str),
                    Some(
                        "DESTROY"
                            | "SACRIFICE"
                            | "TAP"
                            | "UNTAP"
                            | "TAP_OR_UNTAP"
                            | "PUT_COUNTERS"
                            | "GAIN_CONTROL"
                    )
                ) && fields
                    .get("objects")
                    .is_some_and(|o| o["ref"] == "TARGET" && o["slot"] == *slot);
                if here {
                    if !countered {
                        return None;
                    }
                    fields.insert("objects".into(), json!({"ref":"REMEMBERED","key":KEY}));
                }
                fields
                    .values_mut()
                    .try_for_each(|v| used(v, slot, countered))
            }
            Value::Array(items) => items.iter_mut().try_for_each(|v| used(v, slot, countered)),
            _ => Some(()),
        }
    }
    let slots: Vec<Value> = node
        .get("targets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|t| {
            matches!(
                t["stackKind"].as_str(),
                Some("ABILITY" | "ACTIVATED" | "TRIGGERED")
            )
        })
        .map(|t| t["slot"].clone())
        .collect();
    for slot in slots {
        let Some(steps) = node.get_mut("effect").and_then(Value::as_array_mut) else {
            continue;
        };
        let counter = steps.iter().position(|s| {
            s["op"] == "COUNTER_SPELL"
                && s["objects"]["ref"] == "TARGET"
                && s["objects"]["slot"] == slot
                && s.get("abilities").is_some()
                && s.get("rememberSources").is_none()
        });
        let (first, rest) = steps.split_at_mut(counter.map_or(0, |at| at + 1));
        first.iter_mut().try_for_each(|s| used(s, &slot, false))?;
        let before = json!(rest);
        rest.iter_mut()
            .try_for_each(|s| used(s, &slot, counter.is_some()))?;
        if let Some(step) = first.last_mut()
            && before != json!(rest)
        {
            step["rememberSources"] = json!(KEY);
        }
    }
    match node {
        Value::Object(fields) => fields.values_mut().try_for_each(bind_countered_sources),
        Value::Array(items) => items.iter_mut().try_for_each(bind_countered_sources),
        _ => Some(()),
    }
}

/// "For as long as it has a counter on it": "it" is what the effect is about. `None` if the effect
/// doesn't name exactly one such object.
pub(super) fn bind_lasting_tests(ast: Vec<AbilityAST>) -> Option<Vec<AbilityAST>> {
    fn bind(node: &mut Value) -> Option<()> {
        match node {
            Value::Object(fields) => {
                let waiting = fields.get("duration").is_some_and(|d| {
                    d["kind"] == "FOR_AS_LONG_AS" && counter_test(&d["predicate"])
                });
                if waiting {
                    let mut named: Vec<Value> =
                        fields.get("objects").cloned().into_iter().collect();
                    let effects = fields.get("effects").and_then(Value::as_array);
                    for part in effects.into_iter().flatten() {
                        named.push(part.get("affected")?.clone());
                    }
                    let one = named.first()?.clone();
                    if one.get("ref").is_none() || named.iter().any(|n| *n != one) {
                        return None;
                    }
                    let duration = fields.get_mut("duration")?;
                    duration["predicate"] = test_of(&one, &duration["predicate"])?;
                }
                fields.values_mut().try_for_each(bind)
            }
            Value::Array(items) => items.iter_mut().try_for_each(bind),
            _ => Some(()),
        }
    }
    let mut nodes = serde_json::to_value(&ast).ok()?;
    let own = nodes.clone();
    bind_countered_sources(&mut nodes)?;
    if !nodes.to_string().contains("FOR_AS_LONG_AS") {
        return if own == nodes {
            Some(ast)
        } else {
            serde_json::from_value(nodes).ok()
        };
    }
    bind(&mut nodes)?;
    serde_json::from_value(nodes).ok()
}

pub(super) fn duration(pair: Pair<'_, Rule>) -> Option<Value> {
    Some(match pair.as_str() {
        "until end of turn" => json!({"kind":"UNTIL_END_OF_TURN"}),
        "until your next turn" => json!({"kind":"UNTIL_YOUR_NEXT_TURN"}),
        "until end of combat" => json!({"kind":"UNTIL_END_OF_COMBAT"}),
        "for as long as ~ remains on the battlefield" => {
            json!({"kind":"WHILE_SOURCE_ON_BATTLEFIELD"})
        }
        "for as long as you control ~" => {
            json!({"kind":"WHILE_CONTROLLED_BY","player":{"ref":"CONTROLLER"}})
        }
        "for as long as ~ remains tapped"
        | "for as long as ~ remains untapped"
        | "for as long as ~ is tapped"
        | "for as long as ~ is untapped"
        | "for as long as you control ~ and ~ remains tapped"
        | "for as long as ~ remains tapped and you control ~" => {
            // CR 611.2b. Duration predicates run on the player, so test
            // the source object in its live zone, never a player or LKI.
            let tapped = if pair.as_str().ends_with("untapped") {
                "UNTAPPED"
            } else {
                "TAPPED"
            };
            let mut conditions = vec![
                json!({"pred":"SAME_AS","ref":"SELF"}),
                json!({"pred":tapped}),
            ];
            if pair.as_str().contains("you control ~") {
                conditions.push(json!({"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}));
            }
            json!({"kind":"FOR_AS_LONG_AS","predicate":{"pred":"COMPARE","cmp":"GT",
                "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":conditions}},
                "rhs":{"LITERAL":0}}})
        }
        _ => {
            let own = pair.as_str().starts_with("for as long as ~ ");
            let test = trigger::condition(pair.into_inner().next()?)?;
            json!({"kind":"FOR_AS_LONG_AS","predicate":lasting_test(test, own)})
        }
    })
}

pub(super) fn compile(
    vocab: &RulesVocabulary,
    line: &TokenizedAbility,
    id: &str,
    span: (u32, u32),
    costs: &mut BTreeMap<String, CostAST>,
) -> Option<Vec<AbilityAST>> {
    let header = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
    if let Some((clause, body)) = header.split_once(", ")
        && let Some(heads) = trigger::disjoint_heads(clause)
    {
        // A once-only choice or rate limit requires shared identity. Do
        // not duplicate those restrictions across the individual events.
        if body.contains("hasn't been chosen") || body.contains("this ability triggers") {
            return None;
        }
        let mut nodes = vec![];
        for (i, head) in heads.iter().enumerate() {
            let mut mode_costs = BTreeMap::new();
            nodes.extend(compile_header(
                vocab,
                line,
                &format!("{id}e{i}"),
                span,
                &mut mode_costs,
                format!("{head}, {body}"),
            )?);
            if !mode_costs.is_empty() {
                return None;
            }
        }
        return Some(nodes);
    }
    let header = super::quantity_forms::singular(&header).unwrap_or(header);
    let again = header.clone();
    compile_header(vocab, line, id, span, costs, header).or_else(|| {
        // What a mode says about damage or about its amounts can have its own reading.
        let AbilityKind::Modal { modes } = &line.kind else {
            return None;
        };
        let texts: Vec<_> = modes
            .iter()
            .map(|mode| render_tokens(&mode.tokens, "~").to_ascii_lowercase())
            .collect();
        let damage = |text: &String| super::damage_forms::mark(text);
        let amount = |text: &String| super::quantity_forms::mode_text(text);
        let either = |text: &String| amount(text).or_else(|| damage(text));
        let readings: [Reading<'_>; 3] = [&damage, &amount, &either];
        let mut tried: Vec<Vec<Option<String>>> = Vec::new();
        for reading in readings {
            let marked: Vec<_> = texts.iter().map(reading).collect();
            if marked.iter().all(Option::is_none) || tried.contains(&marked) {
                continue;
            }
            costs.clear();
            let read = compile_modes(vocab, line, id, span, costs, again.clone(), &marked);
            if read.is_some() {
                return read;
            }
            tried.push(marked);
        }
        None
    })
}

// CR 601.2b. Conditions on which modes can be selected use the game
// state as the spell is announced. Costs and targets are not yet paid
// or selected, so restrict this grammar to independent state checks.
fn choice_bounds(header: &str, modes: usize, triggered: bool) -> Option<Value> {
    let pass = header.strip_prefix("choose one. if ")?;
    let (test, action) = pass.split_once(", ")?;
    let test = test.strip_suffix(" as you cast ~").unwrap_or(test);
    // CR 603.3c. The spell has been cast, so its costs are known.
    if triggered && matches!(test, "it was kicked" | "~ was kicked") {
        let when = trigger::compare(json!({"MEMORY":"costPaid.kicker"}), "1 or more")?;
        return bounds(when, action, modes);
    }
    let condition = Core::parse(Rule::condition, test).ok()?.next()?;
    if condition.as_str() != test
        || !condition.clone().into_inner().all(|item| {
            matches!(
                item.as_rule(),
                Rule::condition_operator
                    | Rule::opponent_resource
                    | Rule::controls_test
                    | Rule::control_pair
                    | Rule::static_threshold
                    | Rule::speed_test
                    | Rule::resource_test
                    | Rule::zone_count
            ) || matches!(
                item.as_str(),
                "you descended this turn" | "you control a leader" | "you control a commander"
            ) || (item.as_str() == "~ was cast using teamwork"
                && item.as_str() == test
                && action == "choose both instead."
                && modes == 2)
                // The one cost of the card, announced together with both modes.
                || (item.as_rule() == Rule::printed_cost_test
                    && item.as_str() == test
                    && !triggered
                    && action == "choose both instead."
                    && modes == 2)
                // CR 603.3c. The state as the ability is put onto the stack. A
                // spell in the course of being cast could be counted wrongly.
                || (triggered && item.as_rule() == Rule::player_test)
        })
    {
        return None;
    }
    let when = trigger::condition(condition)?;
    bounds(when, action, modes)
}

/// The number of modes that "choose both instead" and the like allow.
fn bounds(when: Value, action: &str, modes: usize) -> Option<Value> {
    let (min, max) = match action {
        "you may choose both instead." if modes == 2 => (1, 2),
        "choose both instead." if modes == 2 => (2, 2),
        "you may choose two instead." => (1, 2),
        "choose two instead." => (2, 2),
        "choose one or more instead." => (1, modes),
        _ => return None,
    };
    let mut bounds = json!({"min":min,"max":max});
    bounds["when"] = when;
    Some(bounds)
}

/// CR 700.2d, 700.2i. Each affordable multiset is one legal option.
/// This keeps the pawprint budget enforceable by the ordinary mode
/// chooser, including replays and copies. A player can also choose none.
/// Process each occurrence in printed order, with fresh target slots.
fn pawprint_choices(
    vocab: &RulesVocabulary,
    line: &TokenizedAbility,
    id: &str,
    mut span: (u32, u32),
    header: &str,
    mut envelope: Value,
) -> Option<Vec<AbilityAST>> {
    let AbilityKind::Modal { modes } = &line.kind else {
        return None;
    };
    let request = header.strip_prefix("choose up to ")?;
    let (budget, permission) = request.split_once(" {p} worth of modes.")?;
    let budget = quantity(budget)?;
    let repeat = match permission {
        "" => false,
        " you may choose the same mode more than once." => true,
        _ => return None,
    };
    if budget == 0 || modes.len() < 2 {
        return None;
    }
    let mut text = Vec::new();
    for mode in modes {
        span.1 = span.1.checked_add(u32::try_from(mode.tokens.len()).ok()?)?;
        text.push(render_tokens(&mode.tokens, "~").to_ascii_lowercase());
    }
    let mut printed = Vec::new();
    for line in &text {
        let (pips, instructions) = line.split_once(" — ")?;
        let n = u32::try_from(pips.matches("{p}").count()).ok()?;
        if n == 0 || n > budget || !pips.trim_start_matches("{p}").is_empty() {
            return None;
        }
        let body = Core::parse(Rule::mode_body, instructions)
            .ok()?
            .next()?
            .into_inner()
            .next()?;
        if body.as_rule() != Rule::instructions {
            return None;
        }
        printed.push((n, body));
    }
    // No recursion or unbounded combinatorial materialization for
    // untrusted text. Count all expanded occurrences, including targets.
    let mut work = fineprint_core::choice::ENUMERATION_LIMIT;
    let mut menu = Vec::new();
    let mut frontier = vec![(0, budget, Vec::<usize>::new())];
    let mut slots = Vec::new();
    while let Some((first, remaining, choices)) = frontier.pop() {
        for (i, (weight, _)) in printed.iter().enumerate().skip(first) {
            let Some(rest) = remaining.checked_sub(*weight) else {
                continue;
            };
            let mut selection = choices.clone();
            selection.push(i);
            let start = slots.len();
            let mut effect = Vec::new();
            let mut key = id.to_string();
            for &index in &selection {
                let body = printed[index].1.clone();
                let cost = u64::try_from(modes[index].tokens.len()).ok()?.max(1);
                work = work.checked_sub(cost)?;
                key.push_str(&format!(".m{index}"));
                let mut targets = Targets {
                    first_slot: slots.len(),
                    slots,
                    spell: true,
                    ..Targets::default()
                };
                effect.extend(targets.sequence(vocab, body)?);
                slots = targets.slots;
            }
            let mut node = json!({"id":key,"effect":effect});
            if slots.len() > start {
                node["targets"] = json!(slots[start..]);
            }
            menu.push(node);
            if rest > 0 {
                frontier.push((i + usize::from(!repeat), rest, selection));
            }
        }
    }
    envelope["textSpan"] = json!(span);
    envelope["modes"] = json!({"min":0,"max":1,"modes":menu});
    trigger::finish(&mut envelope, &text.join(" "))?;
    Some(vec![serde_json::from_value(envelope).ok()?])
}

fn compile_header(
    vocab: &RulesVocabulary,
    line: &TokenizedAbility,
    id: &str,
    span: (u32, u32),
    costs: &mut BTreeMap<String, CostAST>,
    header: String,
) -> Option<Vec<AbilityAST>> {
    compile_modes(vocab, line, id, span, costs, header, &[])
}

/// A header that ends with a full stop as one that ends with a dash, and whether each mode must have
/// a different player as its target (CR 700.2).
fn plain_header(header: String) -> (String, bool) {
    const APART: &str = " each mode must target a different player.";
    let (text, apart) = match header.strip_suffix(APART) {
        Some(text) => (text, true),
        None => (header.as_str(), false),
    };
    let counted = text.strip_suffix('.').filter(|t| {
        t.rsplit_once("choose ").is_some_and(|(_, count)| {
            matches!(
                count,
                "one or both"
                    | "one or more"
                    | "any number"
                    | "one at random"
                    | "one that hasn't been chosen"
                    | "one that hasn't been chosen this turn"
            ) || quantity(count.strip_prefix("up to ").unwrap_or(count)).is_some()
        })
    });
    match counted {
        Some(t) => (format!("{t} —"), apart),
        None => (header, false),
    }
}

/// `other` has another text for some of the modes.
fn compile_modes(
    vocab: &RulesVocabulary,
    line: &TokenizedAbility,
    id: &str,
    mut span: (u32, u32),
    costs: &mut BTreeMap<String, CostAST>,
    header: String,
    other: &[Option<String>],
) -> Option<Vec<AbilityAST>> {
    let AbilityKind::Modal { modes } = &line.kind else {
        return None;
    };
    let tiered = header == "tiered";
    let spree = header == "spree" || tiered;
    let (header, apart) = plain_header(header);
    let mut envelope = json!({"abilityId":id,"kind":"SPELL","effect":[]});
    if let Some(anchor) = &line.anchor {
        envelope["abilityWord"] = json!(anchor);
    }
    if header.contains(" {p} worth of modes.") {
        return pawprint_choices(vocab, line, id, span, &header, envelope);
    }
    let mut targets = Targets::default();
    let mut immediate = false;
    let mut once_per = None;
    let mut conditional = None;
    let mut random = false;
    // CR 700.2d. Preserve the printed modes. Each chosen occurrence
    // gets its own targets when the host expands the proposal.
    let repeated = header
        .strip_prefix("choose ")
        .and_then(|h| h.strip_suffix(". you may choose the same mode more than once."));
    let (min, max) = if let Some(count) = repeated {
        let up_to = count.strip_prefix("up to ");
        let max = usize::try_from(quantity(up_to.unwrap_or(count))?).ok()?;
        if max == 0 {
            return None;
        }
        (if up_to.is_some() { 0 } else { max }, max)
    } else if header.starts_with("choose one. if ") {
        conditional = Some(choice_bounds(&header, modes.len(), false)?);
        (1, 1)
    } else if let Some((event, rest)) = header.split_once(", choose one. if ") {
        // CR 700.2b. The event is read as for "choose one —".
        let plain = format!("{event}, choose one —");
        let mut fields = Core::parse(Rule::mode_header, &plain)
            .ok()?
            .next()?
            .into_inner();
        let beginning = fields.next()?;
        if beginning.as_rule() != Rule::trigger {
            return None;
        }
        immediate = trigger::immediate_subject(&beginning);
        trigger::apply(beginning, &mut envelope)?;
        targets.event = true;
        let bounds = format!("choose one. if {rest}");
        conditional = Some(choice_bounds(&bounds, modes.len(), true)?);
        (1, 1)
    } else if spree {
        (1, if tiered { 1 } else { modes.len() })
    } else {
        let mut fields = Core::parse(Rule::mode_header, &header)
            .ok()?
            .next()?
            .into_inner();
        let beginning = fields.next()?;
        let count = match beginning.as_rule() {
            Rule::trigger => {
                immediate = trigger::immediate_subject(&beginning);
                trigger::apply(beginning, &mut envelope)?;
                targets.event = true;
                targets.departure = matches!(
                    envelope["trigger"]["event"]["kind"].as_str(),
                    Some("DIES" | "LEAVES_BATTLEFIELD" | "SACRIFICED" | "DESTROYED")
                ) && envelope["trigger"]["event"]["subject"]["ref"] == "SELF";
                fields.next()?
            }
            Rule::activated_modes => activated::activation(beginning, &mut envelope)?,
            Rule::mode_number => beginning,
            _ => return None,
        };
        let choice = count.as_str().strip_prefix("choose ")?;
        let choice = choice.strip_suffix(" —").unwrap_or(choice);
        match choice {
            "one at random" if targets.event => {
                random = true;
                (1, 1)
            }
            "one or both" if modes.len() == 2 => (1, 2),
            "one or more" => (1, modes.len()),
            "any number" => (0, modes.len()),
            "one that hasn't been chosen" | "one that hasn't been chosen this turn"
                if targets.event =>
            {
                once_per = Some(if choice.ends_with("this turn") {
                    "TURN"
                } else {
                    "OBJECT"
                });
                (1, 1)
            }
            other => {
                let up_to = other.strip_prefix("up to ");
                let n = usize::try_from(quantity(up_to.unwrap_or(other))?).ok()?;
                if n == 0 {
                    return None;
                }
                (if up_to.is_some() { 0 } else { n }, n)
            }
        }
    };
    if modes.len() < 2 || (repeated.is_none() && modes.len() < max) {
        return None;
    }
    let mut compiled = Vec::with_capacity(modes.len());
    let repeating = repeated.is_some();
    let mut full_text = header;
    let mut mode_costs = BTreeMap::new();
    for (i, mode) in modes.iter().enumerate() {
        let text = match other.get(i) {
            Some(Some(text)) => text.clone(),
            _ => render_tokens(&mode.tokens, "~").to_ascii_lowercase(),
        };
        // CR 702.183a. A name stands before the cost of each mode.
        let text = match text.split_once(" — ") {
            Some((name, rest)) if tiered && !name.starts_with('{') => rest.to_owned(),
            _ => text,
        };
        full_text.push(' ');
        full_text.push_str(&text);
        let mut parts = Core::parse(Rule::mode_body, &text)
            .ok()?
            .next()?
            .into_inner();
        let mode_id = format!("{id}.m{i}");
        let mut body = parts.next()?;
        if spree {
            if body.as_rule() != Rule::cost_prefix {
                return None;
            }
            let cost = activated::cost(body.into_inner().next()?)?;
            mode_costs.insert(mode_id.clone(), serde_json::from_value(cost).ok()?);
            body = parts.next()?;
        }
        if body.as_rule() != Rule::instructions {
            return None;
        }
        // A mode cannot borrow another mode's antecedent.
        targets.recent_group = None;
        targets.recent_object = None;
        targets.recent_permanent = None;
        targets.recent_player = None;
        targets.recent_moved = false;
        targets.immediate_subject = immediate;
        targets.spell = envelope["kind"] == "SPELL";
        let start = targets.slots.len();
        targets.first_slot = start;
        let effect = targets.sequence(vocab, body)?;
        let mut node = json!({"id":mode_id,"effect":effect});
        if let Some(payment) = mode_costs.get(&mode_id) {
            node["cost"] = json!([payment]);
        }
        if start < targets.slots.len() {
            node["targets"] = json!(targets.slots[start..]);
        }
        compiled.push(node);
        span.1 = span.1.checked_add(u32::try_from(mode.tokens.len()).ok()?)?;
    }
    let mut nodes = vec![];
    if spree {
        nodes.push(
            serde_json::from_value(json!({"abilityId":format!("{id}.spree"),
            "textSpan":span,"kind":"KEYWORD","keyword":if tiered { "TIERED" } else { "SPREE" }}))
            .ok()?,
        );
    }
    envelope["textSpan"] = json!(span);
    envelope["modes"] = json!({"min":min,"max":max,"modes":compiled});
    if repeating {
        envelope["modes"]["repeatsAllowed"] = json!(true);
    }
    if let Some(bounds) = conditional {
        envelope["modes"]["conditional"] = bounds;
    }
    if random {
        envelope["modes"]["random"] = json!(true);
    }
    if apart {
        envelope["modes"]["differentTargets"] = json!(true);
    }
    if let Some(period) = once_per {
        envelope["modes"]["oncePer"] = json!(period);
    }
    trigger::finish(&mut envelope, &full_text)?;
    nodes.push(serde_json::from_value(envelope).ok()?);
    *costs = mode_costs;
    Some(nodes)
}

/// CR 715.2b, 715.2c. A line shared by multiple chapter numerals creates
/// an independent trigger for each crossing, even if the effect is identical.
pub(super) fn chapters(
    vocab: &RulesVocabulary,
    line: &TokenizedAbility,
    id: &str,
    span: (u32, u32),
) -> Option<Vec<AbilityAST>> {
    let AbilityKind::Chapter { chapters } = &line.kind else {
        return None;
    };
    if chapters.is_empty() || chapters.contains(&0) {
        return None;
    }
    let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
    let line_text = text.clone();
    let read = |text: &str| {
        let body = Core::parse(Rule::mode_body, text)
            .ok()?
            .next()?
            .into_inner()
            .next()?;
        if body.as_rule() != Rule::instructions {
            return None;
        }
        let mut targets = Targets::default();
        let effect = targets.sequence(vocab, body)?;
        // CR 107.3i. Checked against the printed words, which a rewording below can drop.
        effect
            .iter()
            .all(|step| super::quantity_forms::value_settles_x(&line_text, step))
            .then_some((effect, targets))
    };
    let (effect, targets) = read(&text)
        .or_else(|| read(&super::damage_forms::mark(&text)?))
        .or_else(|| read(&super::quantity_forms::mode_text(&text)?))
        .or_else(|| read(&super::quantity_forms::mark(&text)?))?;
    let mut seen = std::collections::BTreeSet::new();
    chapters
        .iter()
        .map(|n| {
            if !seen.insert(n) {
                return None;
            }
            let mut chapter = json!({"abilityId":format!("{id}.chapter{n}"),"textSpan":span,
            "kind":"TRIGGERED","trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_PUT",
            "subject":{"ref":"SELF"},"filters":{"chapter":n}}},"effect":effect});
            if !targets.slots.is_empty() {
                chapter["targets"] = json!(targets.slots);
            }
            serde_json::from_value(chapter).ok()
        })
        .collect()
}

// CR 702.155b, 715.2. The entry choice is bounded by the highest printed
// chapter on this face. A missing final chapter must not silently lower that
// bound or leave the host an executable choice with no legal domain.
pub(super) fn bind_read_ahead(lines: &mut [super::ParsedAbility], face: &TokenizedFace) {
    let last = face
        .abilities
        .iter()
        .zip(lines.iter())
        .filter_map(|(input, line)| {
            let AbilityKind::Chapter { chapters } = &input.kind else {
                return None;
            };
            Some((*chapters.last()?, !line.ast.is_empty()))
        })
        .max();
    if matches!(last, Some((_, true))) {
        return;
    }
    for (input, line) in face.abilities.iter().zip(lines) {
        if line
            .ast
            .iter()
            .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == "READ_AHEAD"))
        {
            line.ast.clear();
            line.mode_costs.clear();
            line.required_native.clear();
            line.confidence = 0;
            line.residue = input.original.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::normalize::normalize_card;

    /// REQ-ING-010. Keep an impossible entry choice out of the smoke trial.
    #[test]
    fn read_ahead_requires_the_final_chapter_of_its_own_face() {
        for (tail, valid) in [
            ("", false),
            ("\nI — Unknown operation.", false),
            ("\nI — Draw a card.\nII — Unknown operation.", false),
            ("\nI — Unknown operation.\nII, III — You gain 2 life.", true),
            ("\nI, II — Draw two cards.", true),
        ] {
            let card = normalize_card(&json!({
                "oracle_id":"00000000-0000-0000-0000-000000000098", "name":"Synthetic Sequence",
                "layout":"saga","type_line":"Enchantment — Saga","mana_cost":"{2}",
                "oracle_text":format!("Read ahead{tail}"),"keywords":["Read ahead"],
            }))
            .unwrap();
            let config = crate::tokenize::TokenizerConfig::default();
            let grammar = super::super::Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
            let parsed = grammar.parse(&card);
            let build = crate::status::build(
                std::slice::from_ref(&card),
                &grammar,
                &crate::status::Overrides::default(),
                &BTreeMap::new(),
            )
            .unwrap();
            assert!(
                !build
                    .issues
                    .values()
                    .flatten()
                    .any(|reason| reason.contains("missing chapter")),
                "{tail}: {:?}",
                build.issues
            );
            let first = &parsed.abilities[0][0];
            assert_eq!(first.residue.is_empty(), valid, "{tail}: {parsed:?}");
            assert_eq!(!first.ast.is_empty(), valid);
            if !valid {
                assert!(first.required_native.is_empty());
                assert_eq!(first.confidence, 0);
                assert!(!parsed.fully_parsed());
            }
        }
    }

    fn modal(text: &str) -> Option<Value> {
        modal_nodes(text)?.as_array()?.first().cloned()
    }

    fn modal_nodes(text: &str) -> Option<Value> {
        let card = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000098", "name":"Synthetic Mode Source",
            "layout":"normal","type_line":"Creature","mana_cost":"{2}","power":"1","toughness":"2",
            "oracle_text":text,
        }))
        .unwrap();
        let parsed = super::super::Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &crate::tokenize::TokenizerConfig::default(),
        )
        .parse(&card);
        if !parsed.fully_parsed() {
            return None;
        }
        serde_json::to_value(&parsed.abilities.first()?.first()?.ast).ok()
    }

    #[test]
    fn req_ing_009_mode_choice_at_announcement() {
        let text = "Choose one. If you control a leader as you cast Synthetic Mode Source, you may choose both instead.\n• Draw a card.\n• You gain 3 life.";
        let parsed = modal(text).unwrap();
        let set = &parsed["modes"];
        assert_eq!(set["max"], 1);
        assert_eq!(set["conditional"]["min"], 1);
        assert_eq!(set["conditional"]["max"], 2);
        assert!(
            set["conditional"]["when"]
                .to_string()
                .contains("controlsLeader")
        );
        let forced = text
            .replace("you may choose", "choose")
            .replace("leader", "creature");
        assert_eq!(modal(&forced).unwrap()["modes"]["conditional"]["min"], 2);
        let team = text.replace(
            "you control a leader as you cast Synthetic Mode Source",
            "Synthetic Mode Source was cast using teamwork",
        );
        assert!(modal(&team).is_none());
        let team = modal(&team.replace("you may choose", "choose")).unwrap();
        let bounds = &team["modes"]["conditional"];
        assert_eq!(bounds["min"], 2);
        assert_eq!(bounds["when"]["lhs"]["MEMORY"], "costPaid.teamwork");
        assert!(modal(&text.replace("leader", "creature with invalid quality")).is_none());
        assert!(modal(&format!("{text}\n• Draw two cards.")).is_none());
        assert!(
            modal(&text.replace("you control a leader", "Synthetic Mode Source was kicked"))
                .is_none()
        );
    }

    /// REQ-ING-009. CR 700.2, 702.183a. More headers of modes, and what they say about the choice.
    #[test]
    fn req_ing_009_other_headers_of_modes() {
        let two = "\n• Target player draws a card.\n• Target player gains 3 life.";
        let a = modal(&format!(
            "{{4}}: Choose one. Activate only as a sorcery.{two}"
        ))
        .unwrap();
        assert_eq!(a["kind"], "ACTIVATED");
        assert_eq!(a["modes"]["max"], 1);
        assert!(a.to_string().contains("SORCERY"), "{a}");
        let enters = "When Synthetic Mode Source enters, choose";
        let a = modal(&format!("{enters} one at random —{two}")).unwrap();
        assert_eq!(a["modes"]["random"], true);
        let apart = "Each mode must target a different player.";
        let a = modal(&format!("{enters} one or both. {apart}{two}")).unwrap();
        assert_eq!(a["modes"]["differentTargets"], true);
        assert_eq!(a["modes"]["max"], 2);
        assert!(modal(&format!("Choose one or both. {apart}{two}")).is_none());
        assert!(
            modal(&format!(
                "{enters} one or both. {apart}\n• Draw a card.\n• You gain 3 life."
            ))
            .is_none()
        );
        assert!(modal(&format!("Choose one at random —{two}")).is_none());
        let tiered =
            "Tiered\n• First Step — {0} — Draw a card.\n• Next Step — {2} — Draw two cards.";
        let nodes = modal_nodes(tiered).unwrap();
        assert_eq!(nodes[0]["keyword"], "TIERED");
        assert_eq!(nodes[1]["modes"]["max"], 1);
        assert_eq!(nodes[1]["modes"]["modes"][1]["cost"][0]["mana"], "{2}");
        assert!(
            modal_nodes("Tiered\n• First Step — Draw a card.\n• Next Step — {2} — Draw two cards.")
                .is_none()
        );
    }

    /// REQ-ING-009. CR 113.7a. "That permanent" after a countered ability is its source.
    #[test]
    fn req_ing_009_source_of_a_countered_ability() {
        let mut a = json!({"targets":[{"slot":0,"stackKind":"ABILITY"}],"effect":[
            {"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},"abilities":"ONLY"},
            {"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":0}}]});
        let mut wrong = a.clone();
        wrong["effect"].as_array_mut().unwrap().remove(0);
        assert!(bind_countered_sources(&mut wrong).is_none());
        bind_countered_sources(&mut a).unwrap();
        assert_eq!(a["effect"][0]["rememberSources"], "countered");
        assert_eq!(a["effect"][0]["objects"]["ref"], "TARGET");
        assert_eq!(
            a["effect"][1]["objects"],
            json!({"ref":"REMEMBERED","key":"countered"})
        );
    }

    #[test]
    fn req_ing_009_random_trial_tables_are_indivisible() {
        let text = "When ~ enters, roll a d8 and add 1.\n1–3 | Draw a card.\n4–7 | You gain 2 life.\n8+ | Draw two cards.";
        let t = modal(&text.replace('~', "Synthetic Mode Source")).unwrap();
        let op = &t["effect"][0];
        assert_eq!(op["op"], "RANDOM_TRIAL");
        assert_eq!(op["modifier"]["LITERAL"], 1);
        assert_eq!(op["body"].as_array().unwrap().len(), 3);
        let choose = "Choose target creature, then roll a d6.\n1-3 | Tap it.\n4-6 | Untap it.";
        let spell = modal(choose).unwrap();
        assert_eq!(spell["targets"].as_array().unwrap().len(), 1);
        assert!(modal(&choose.replace("4-6", "3-6")).is_none());
        assert!(modal(&choose.replace("4-6", "5-6")).is_none());
        assert!(modal(&choose.replace("4-6", "4-5")).is_none());
        assert!(modal(&choose.replace("Untap it", "Unrecognized word")).is_none());
    }

    #[test]
    fn req_ing_009_spree_accepts_cost_lines_without_bullets() {
        let bare = "Spree\n+ {U} — Draw two cards.\n+ {3}{W} — Tap target creature.";
        let bulleted = bare.replace("+ ", "• + ");
        let nodes = modal_nodes(bare).unwrap();
        let old = modal_nodes(&bulleted).unwrap();
        assert_eq!(nodes[1]["modes"], old[1]["modes"]);
        assert_eq!(nodes[1]["modes"]["modes"][0]["cost"][0]["mana"], "{U}");
        assert!(modal(&bare.replace("+ {U}", "+ unknown")).is_none());
    }

    /// REQ-ING-009. CR 115.3, 700.2. An initial "another" in
    /// the second mode excludes the source. A later reference within
    /// that mode still has its own independently numbered slot.
    #[test]
    fn req_ing_009_another_cannot_refer_across_modes() {
        let line = "Whenever this creature enters or attacks, choose one —\n• Tap target creature.\n• Airbend another target nonland permanent you control.";
        let nodes = modal_nodes(line).unwrap();
        for entry in nodes.as_array().unwrap() {
            let target = &entry["modes"]["modes"][1]["targets"][0];
            assert_eq!(target["slot"], 1);
            assert!(target.get("previous").is_none());
            assert!(target["selector"].to_string().contains("SELF"));
        }
        assert!(modal_nodes(&line.replace("another target", "a different target")).is_none());
        let line = "When this creature enters, choose up to one —\n• Counter target spell, activated ability, or triggered ability. Its controller draws a card.\n• Destroy another target creature or luminary. Its controller draws a card.";
        let nodes = modal_nodes(line).unwrap();
        let mode = &nodes[0]["modes"]["modes"][1];
        assert_eq!(mode["effect"][1]["player"]["of"]["slot"], 1);
        assert!(mode["targets"][0].get("previous").is_none());
    }

    #[test]
    fn req_ing_009_disjoint_modal_heads_keep_mode_scope() {
        let text = "Whenever this creature enters or attacks, choose one —\n• Tap target creature.\n• Draw two cards.";
        let nodes = modal_nodes(text).unwrap();
        assert_eq!(nodes.as_array().unwrap().len(), 2);
        for (i, event) in ["ENTERS", "ATTACKS"].into_iter().enumerate() {
            assert_eq!(nodes[i]["trigger"]["event"]["kind"], event);
            assert_eq!(nodes[i]["modes"]["modes"][0]["targets"][0]["slot"], 0);
        }
        assert_ne!(nodes[0]["abilityId"], nodes[1]["abilityId"]);
        assert!(modal(&text.replace("choose one", "choose one that hasn't been chosen")).is_none());
        assert!(modal(&text.replace("Draw two cards", "Perform an unknown operation")).is_none());
    }

    #[test]
    fn req_ing_009_modal_once_per_source_or_turn() {
        for (scope, period) in [("", "OBJECT"), (" this turn", "TURN")] {
            let value=modal(&format!("Whenever another creature enters, choose one that hasn't been chosen{scope} —\n• Tap that creature.\n• Draw two cards.")).unwrap();
            assert_eq!(value["modes"]["oncePer"], period);
            assert_eq!(
                value["trigger"]["event"]["bind"]["object"],
                "$triggerSubject"
            );
        }
        assert!(modal("Choose one that hasn't been chosen —\n• Draw a card.\n• Scry 1.").is_none());
        assert!(modal("Choose one —\n• Tap two target creatures.\n• Untap them.").is_none());
        let modes = modal("Choose any number —\n• Draw two cards.\n• You gain 3 life.").unwrap();
        assert_eq!(modes["modes"]["min"], 0);
        assert_eq!(modes["modes"]["max"], 2);
    }
}
