// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Reads a line part by part (REQ-ING-006).
//!
//! The grammar reads whole lines. This module takes over a line that it leaves as residue, splits
//! it into steps and reads each step with a blank in place of a part that the grammar doesn't know
//! there: a reference to an earlier step, the rest of a conditional sentence, or a description.
//! The blank is an ordinary phrase, so that the grammar reads the step, and what the grammar makes
//! of the blank is then replaced by the reading of the part. Every action takes every part that
//! way.
//!
//! The line still compiles atomically: a part without a reading, a blank that isn't found again, or
//! a reference with more than one candidate leaves the whole line as residue.

mod around;
mod blank;
mod deeds;
mod phrase;
mod results;
mod sound;
mod steps;

use fineprint_dsl::ability::AbilityAST;
use results::Found;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

/// The most readings by the grammar that one line may take.
const BUDGET: u32 = 500;

/// The grammar's reading of one line of text.
pub(super) type Read<'a> = &'a dyn Fn(&str) -> Option<AbilityAST>;

struct Reader<'a> {
    read: Read<'a>,
    /// The reading of a whole ability in quotes.
    own: Read<'a>,
    /// What comes before the instructions: a trigger condition or a cost, with its separator.
    head: String,
    /// The ability around the instructions.
    envelope: Value,
    /// The same with the names that the instructions use for what the event is about.
    named: RefCell<Value>,
    /// The descriptions that the blank nouns of the head stand for.
    nouns: Vec<(&'static str, Vec<Value>)>,
    /// What the condition in the head stands for, when it is a blank.
    condition: Option<Value>,
    known: RefCell<BTreeMap<String, Option<Value>>>,
    budget: &'a Cell<u32>,
    /// Whether the head is made up, so that nothing can mean its event.
    alone: bool,
}

/// Instructions with the targets that they use.
#[derive(Clone, Debug, Default)]
struct Reading {
    effect: Vec<Value>,
    targets: Vec<Value>,
}

/// What earlier steps leave for later ones.
#[derive(Clone, Debug, Default)]
struct Scope {
    found: Vec<Found>,
    /// The number of target slots that are taken.
    slots: usize,
    /// The number of variables that are taken.
    names: usize,
    /// The player who acts, for "they".
    actor: Option<Value>,
}

thread_local! {
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// Reads the ability in quotes, which can need its own parts.
fn apart<T>(read: impl FnOnce() -> T) -> T {
    let busy = BUSY.replace(false);
    let out = read();
    BUSY.set(busy);
    out
}

impl Scope {
    /// Whether the grammar can read `step` alone: it says nothing that an earlier step can mean.
    fn free(&self, step: &str) -> bool {
        let first = self.names == 0 && self.found.is_empty();
        first || !(steps::points_back(step) || steps::compares(step) && self.objects())
    }

    /// Whether earlier steps name objects.
    fn objects(&self) -> bool {
        self.found.iter().any(|f| !f.player)
    }
}

/// The reading of `text`, if its parts have one.
pub(super) fn compile(text: &str, read: Read<'_>, own: Read<'_>) -> Option<AbilityAST> {
    // The readings that this one asks for use the grammar alone.
    if BUSY.replace(true) {
        return None;
    }
    let budget = Cell::new(BUDGET);
    let out = compile_(text, read, own, &budget)
        .filter(|a| serde_json::to_value(a).is_ok_and(|a| sound::sound(text, &a)));
    BUSY.set(false);
    out
}

fn compile_(text: &str, read: Read<'_>, own: Read<'_>, budget: &Cell<u32>) -> Option<AbilityAST> {
    let text = text.strip_suffix('.').unwrap_or(text);
    let whole = Reader::bare(read, own, "", budget);
    // Descriptions are read on their own, in the instructions of a trigger.
    let mut frame = Reader::new(&whole, None, "when ~ enters, ")?;
    frame.alone = true;
    for (head, body) in steps::heads(text) {
        if let Some(reader) = Reader::new(&whole, Some(&frame), head) {
            if let Some(ability) = reader.line(body) {
                return Some(ability);
            }
            break;
        }
    }
    // Any other kind of ability, with blanks for its descriptions only.
    if text.contains(". ") && !text.contains(". activate only ") && !text.contains('"') {
        return None;
    }
    let found = deeds::line(&whole, &frame, text)?;
    let mut ability = found.ability;
    for (noun, list) in &found.nouns {
        blank::describe(&mut ability, noun, list);
    }
    blank::settled(std::slice::from_ref(&ability)).then_some(())?;
    blank::aimed(&ability, 0).then_some(())?;
    serde_json::from_value(ability).ok()
}

impl<'a> Reader<'a> {
    fn bare(read: Read<'a>, own: Read<'a>, head: &str, budget: &'a Cell<u32>) -> Self {
        Self {
            read,
            own,
            head: head.to_owned(),
            envelope: Value::Null,
            named: RefCell::default(),
            nouns: Vec::new(),
            condition: None,
            known: RefCell::default(),
            budget,
            alone: false,
        }
    }

    fn new(all: &Self, frame: Option<&Self>, head: &str) -> Option<Self> {
        let mut reader = Self::bare(all.read, all.own, head, all.budget);
        let mut envelope = match reader.whole(blank::REST) {
            Some(envelope) => envelope,
            None => {
                if let Some(reader) = frame.and_then(|frame| Self::intervening(all, frame, head)) {
                    return Some(reader);
                }
                // A description in the head that the grammar doesn't know there.
                let text = format!("{head}{}", blank::REST);
                let found = frame.and_then(|frame| deeds::line(all, frame, &text))?;
                reader.head = found.text.strip_suffix(blank::REST)?.to_owned();
                reader.nouns = found.nouns;
                found.ability
            }
        };
        matches!(
            envelope["kind"].as_str(),
            Some("SPELL" | "TRIGGERED" | "ACTIVATED")
        )
        .then_some(())?;
        // "Whenever [event] this turn" makes a delayed trigger, which isn't a head.
        (head.is_empty() || envelope["kind"] != "SPELL").then_some(())?;
        (blank::rests(&envelope["effect"]) == 1).then_some(())?;
        let fields = envelope.as_object_mut()?;
        fields.remove("effect");
        (fields.remove("targets").is_none()).then_some(())?;
        reader.named = RefCell::new(envelope.clone());
        reader.envelope = envelope;
        Some(reader)
    }

    /// "Whenever [event], if [condition], " with a condition that the grammar doesn't know there.
    fn intervening(all: &Self, frame: &Self, head: &str) -> Option<Self> {
        const KNOWN: &str = "if you control a creature, ";
        let (event, condition) = head.split_once(", if ")?;
        let condition = condition.strip_suffix(", ")?;
        (!condition.contains(", ") && !KNOWN.contains(condition)).then_some(())?;
        let plain = Self::new(all, Some(frame), &format!("{event}, "))?;
        let cond = phrase::Parts::new(&plain, &Scope::default()).condition(condition)?;
        let mut reader = Self::new(all, Some(frame), &format!("{event}, {KNOWN}"))?;
        let named = join(&plain.named.borrow(), &{
            let mut other = reader.envelope.clone();
            other.as_object_mut()?.remove("interveningIf")?;
            other
        })?;
        let mut held = reader.envelope.clone();
        for (key, v) in named.as_object()? {
            held[key] = v.clone();
        }
        reader.named = RefCell::new(held);
        reader.condition = Some(cond);
        Some(reader)
    }

    /// The grammar's reading of the instructions `body` after the head.
    fn whole(&self, body: &str) -> Option<Value> {
        let text = format!("{}{body}.", self.head);
        if let Some(known) = self.known.borrow().get(&text) {
            return known.clone();
        }
        let left = self.budget.get().checked_sub(1)?;
        self.budget.set(left);
        let value = (self.read)(&text).and_then(|a| serde_json::to_value(a).ok());
        self.known.borrow_mut().insert(text, value.clone());
        value
    }

    /// The grammar's reading of some steps: the ability around them must stay the same.
    fn plain(&self, body: &str) -> Option<Reading> {
        let mut ability = self.whole(body)?;
        let fields = ability.as_object_mut()?;
        let Some(Value::Array(effect)) = fields.remove("effect") else {
            return None;
        };
        let targets = match fields.remove("targets") {
            None => Vec::new(),
            Some(Value::Array(targets)) => targets,
            Some(_) => return None,
        };
        if self.alone {
            let text = json!([effect, targets]).to_string();
            if text.contains("\"$") || text.contains("event.") {
                return None;
            }
        }
        // The way that a target is chosen belongs to the whole ability.
        if ability != self.envelope {
            let named = join(&self.named.borrow(), &ability)?;
            self.named.replace(named);
        }
        Some(Reading { effect, targets })
    }

    fn line(&self, body: &str) -> Option<AbilityAST> {
        let steps = steps::sentences(body)?;
        let mut scope = Scope::default();
        let mut reading = self.sequence(&steps, &mut scope)?;
        let mut ability = self.named.borrow().clone();
        if let Some(condition) = &self.condition {
            ability["interveningIf"] = condition.clone();
        }
        for (noun, list) in &self.nouns {
            blank::describe(&mut ability, noun, list);
        }
        if !reading.targets.is_empty() {
            super::selection::relate_slots(&mut reading.targets);
            ability["targets"] = Value::Array(reading.targets);
        }
        ability["effect"] = Value::Array(reading.effect);
        blank::settled(std::slice::from_ref(&ability)).then_some(())?;
        super::trigger::last_known(&mut ability, body);
        blank::capture(&mut ability["effect"])?;
        blank::release(&mut ability);
        blank::others(&mut ability);
        blank::aimed(&ability, 0).then_some(())?;
        serde_json::from_value(ability).ok()
    }

    /// Reads steps in order. The grammar takes as many at once as it can.
    fn sequence(&self, steps: &[String], scope: &mut Scope) -> Option<Reading> {
        let Some(first) = steps.first() else {
            return Some(Reading::default());
        };
        // "You may [action]. If you do, [rest]" and "If [condition], [rest]".
        if let Some(reading) = self.branch(steps, scope) {
            return Some(reading);
        }
        if scope.free(first) {
            for n in (1..=steps.len()).rev() {
                let text = steps[..n].join(". ");
                if let Some(reading) = self.plain(&text) {
                    return self.then(reading, &text, &steps[n..], scope);
                }
            }
        }
        let before = scope.clone();
        if let Some(reading) = self.around(steps, scope) {
            return Some(reading);
        }
        *scope = before.clone();
        if let Some(reading) = self.deed(first, scope)
            && let Some(reading) = self.then(reading, first, &steps[1..], scope)
        {
            return Some(reading);
        }
        *scope = before;
        // Actions that one sentence joins.
        for (left, right) in steps::joined(first) {
            let parts = [&[left, right], &steps[1..]].concat();
            let mut inner = scope.clone();
            if let Some(reading) = self.sequence(&parts, &mut inner) {
                *scope = inner;
                return Some(reading);
            }
        }
        None
    }

    /// Adds the steps after `reading`, which can refer to what it did.
    fn then(
        &self,
        mut reading: Reading,
        text: &str,
        rest: &[String],
        scope: &mut Scope,
    ) -> Option<Reading> {
        blank::hold(&mut reading, scope.slots);
        self.follow(reading, text, rest, scope)
    }

    /// The same for a reading whose targets have their numbers.
    fn follow(
        &self,
        mut reading: Reading,
        text: &str,
        rest: &[String],
        scope: &mut Scope,
    ) -> Option<Reading> {
        scope.slots += reading.targets.len();
        if rest.is_empty() {
            return Some(reading);
        }
        let mut inner = scope.clone();
        let mark = results::record(&mut reading, text, &mut inner);
        results::forget(&reading.effect, &mut inner);
        let more = self.sequence(rest, &mut inner)?;
        *scope = Scope {
            found: scope.found.clone(),
            actor: scope.actor.clone(),
            ..inner
        };
        if results::shared_count(&reading.effect, &more.effect) {
            return None;
        }
        reading.targets.extend(more.targets);
        results::attach(&mut reading.effect, more.effect, &mark);
        Some(reading)
    }

    /// A step whose reading holds the reading of what follows it.
    fn branch(&self, steps: &[String], scope: &mut Scope) -> Option<Reading> {
        let first = steps.first()?;
        let (opening, inner, after) = if let Some(second) = steps.get(1)
            && let Some((word, rest)) = steps::outcome(second)
            && first.starts_with("you may ")
        {
            (format!("{first}. {word}"), rest, &steps[2..])
        } else {
            let (condition, rest) = steps::condition(first)?;
            (condition.to_owned(), rest, &steps[1..])
        };
        // What the grammar reads together stays together.
        for n in (1..=steps.len()).rev() {
            let text = steps[..n].join(". ");
            if !steps::points_back(first) && self.plain(&text).is_some() {
                return None;
            }
        }
        let text = format!("{opening}{}", blank::REST);
        let mut reading = self.plain(&text).or_else(|| {
            results::resolve(&text, &scope.found)
                .into_iter()
                .find_map(|(text, found)| {
                    let mut reading = self.plain(&text)?;
                    blank::point(&mut reading, &found)?;
                    Some(reading)
                })
        })?;
        (blank::rests(&json!(reading.effect)) == 1).then_some(())?;
        let mut trial = scope.clone();
        blank::hold(&mut reading, trial.slots);
        trial.slots += reading.targets.len();
        let mut inside = trial.clone();
        results::targets_of(&reading, &opening, &mut inside, blank::HELD);
        // "When you do" makes an ability with targets of its own.
        let blank = json!([blank::rest()]);
        if let Some(at) = reading
            .effect
            .iter()
            .position(|v| v["op"] == "REFLEXIVE_TRIGGER" && v["effect"] == blank)
        {
            let mut own = Scope {
                names: 1,
                ..Scope::default()
            };
            let clean = own.clone();
            let (body, after) = self.inside(inner, after, &mut own, &clean)?;
            let trigger = &mut reading.effect[at];
            trigger["effect"] = Value::Array(body.effect);
            if !body.targets.is_empty() {
                trigger["targets"] = Value::Array(body.targets);
            }
            blank::release(trigger);
            let more = self.sequence(after, &mut trial)?;
            *scope = trial;
            reading.targets.extend(more.targets);
            reading.effect.extend(more.effect);
            return Some(reading);
        }
        let (body, after) = self.inside(inner, after, &mut trial, &inside)?;
        reading.targets.extend(body.targets);
        blank::splice(&mut reading.effect, &body.effect)?;
        // "Otherwise, [rest]"
        let mut after = after;
        if let Some(other) = after.first().and_then(|step| steps::otherwise(step))
            && let Some(last) = reading.effect.last_mut()
            && last["op"] == "IF"
            && last["else"].is_null()
        {
            let (body, rest) = self.inside(other, &after[1..], &mut trial, &inside)?;
            reading.targets.extend(body.targets);
            last["else"] = Value::Array(body.effect);
            after = rest;
        }
        results::forget(&reading.effect, &mut trial);
        let more = self.sequence(after, &mut trial)?;
        *scope = trial;
        reading.targets.extend(more.targets);
        reading.effect.extend(more.effect);
        Some(reading)
    }

    /// Instructions inside of another one. Later sentences that point at what they did belong to
    /// them.
    fn inside<'s>(
        &self,
        first: &str,
        after: &'s [String],
        scope: &mut Scope,
        inside: &Scope,
    ) -> Option<(Reading, &'s [String])> {
        let own = after
            .iter()
            .take_while(|step| {
                steps::points_back(step)
                    && steps::outcome(step).is_none()
                    && steps::otherwise(step).is_none()
            })
            .count();
        for n in (0..=own).rev() {
            let mut held = vec![first.to_owned()];
            held.extend_from_slice(&after[..n]);
            let mut inside = inside.clone();
            inside.slots = scope.slots;
            inside.names = scope.names;
            if let Some(found) = self.sequence(&held, &mut inside) {
                scope.slots = inside.slots;
                scope.names = inside.names;
                return Some((found, &after[n..]));
            }
        }
        None
    }
}

/// Two readings of the same head. They can differ only in the names for what the event is about.
fn join(a: &Value, b: &Value) -> Option<Value> {
    if a == b {
        return Some(a.clone());
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut out = x.clone();
            for (key, v) in y {
                let v = match x.get(key) {
                    Some(old) => join(old, v)?,
                    None if key == "bind" => v.clone(),
                    None if v.is_string() && v.as_str()?.starts_with('$') => v.clone(),
                    None => return None,
                };
                out.insert(key.clone(), v);
            }
            x.keys()
                .all(|key| {
                    y.contains_key(key)
                        || key == "bind"
                        || x[key].as_str().is_some_and(|v| v.starts_with('$'))
                })
                .then_some(Value::Object(out))
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .map(|(a, b)| join(a, b))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        _ => None,
    }
}
