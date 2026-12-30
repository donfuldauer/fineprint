// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The amounts of quantity_forms.pest (REQ-ING-005, REQ-DSL-013). Every clause that counts
//! something can use them. A word that an amount can't express keeps the whole line as residue.

use super::{
    amounts::bind_x,
    selection,
    semantic::{Core, Rule, Targets, literal, quantity},
};
use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

/// Stands for "where X is" in a line that this module reads. No printed line contains it.
const MARK: &str = " § ";
/// The words that define X.
const WHERE: &str = ", where x is ";
/// Words of objects whose attribute can also be printed after it ("the power of that creature").
const OWNERS: [&str; 10] = [
    "that creature",
    "that permanent",
    "that card",
    "that spell",
    "the sacrificed creature",
    "the sacrificed artifact",
    "the sacrificed permanent",
    "the discarded card",
    "the exiled card",
    "~",
];

/// The same line with an equivalent wording of its amounts.
fn reworded(text: &str) -> String {
    let mut line = singular(text).unwrap_or_else(|| text.to_owned());
    for stat in ["power", "toughness", "mana value"] {
        for owner in OWNERS {
            line = line.replace(
                &format!("the {stat} of {owner}"),
                &format!("{owner}'s {stat}"),
            );
        }
        // CR 115.1. "Equal to the power of target creature you control".
        let prefix = format!("the {stat} of target ");
        if let Some((before, rest)) = line.split_once(&prefix) {
            let end = rest.find([',', '.']).unwrap_or(rest.len());
            let (noun, after) = rest.split_at(end);
            line = format!("{before}target {noun}'s {stat}{after}");
        }
    }
    for word in ["leader", "commander"] {
        line = line.replace(
            &format!("you've cast a {word} from the command zone"),
            &format!("you've cast your {word} from the command zone"),
        );
    }
    difference(&line).unwrap_or(line)
}

/// "If you have fewer than five cards in hand, draw cards equal to the difference."
fn difference(line: &str) -> Option<String> {
    const DRAW: &str = " cards in hand, draw cards equal to the difference";
    let (before, rest) = line.split_once(DRAW)?;
    let (_, n) = before.rsplit_once("if you have fewer than ")?;
    if n.contains(' ') || rest.contains("the difference") {
        return None;
    }
    quantity(n)?;
    Some(format!(
        "{before} cards in hand, draw cards equal to {n} minus the number of cards in your hand{rest}"
    ))
}

/// CR 201.5c. The name of a pair takes a plural verb ("When ~ enter, ..."). It names one object.
pub(super) fn singular(text: &str) -> Option<String> {
    ["enter", "attack", "block", "die", "deal combat damage"]
        .iter()
        .find_map(|verb| {
            let (word, object) = verb.split_once(' ').unwrap_or((verb, ""));
            ["when ", "whenever "].iter().find_map(|when| {
                let head = format!("{when}~ {verb}");
                let rest = text.strip_prefix(&head)?;
                rest.starts_with([',', ' ']).then(|| {
                    let object = if object.is_empty() {
                        String::new()
                    } else {
                        format!(" {object}")
                    };
                    format!("{when}~ {word}s{object}{rest}")
                })
            })
        })
}

/// Whether X is one of the words of `s`.
fn names_x(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "x")
}

/// Marks the one definition of X in `text`, if nothing else in the line can define or use X.
pub(super) fn mark(text: &str) -> Option<String> {
    let (before, after) = text.split_once(WHERE)?;
    // An X in a cost or in a quoted ability has another meaning or scope.
    if after.contains(WHERE)
        || text.contains(['§', '"', '\n'])
        || before
            .split_once(": ")
            .is_some_and(|(cost, _)| names_x(cost))
    {
        return None;
    }
    let (value, later) = after.split_at(after.find('.').unwrap_or(after.len()));
    // CR 107.3i. A later sentence can use the same X. The definition then follows that sentence.
    let mut cut = 0;
    let mut at = 0;
    for sentence in later.split_inclusive('.') {
        if names_x(sentence) {
            cut = at + sentence.trim_end_matches('.').len();
        }
        at += sentence.len();
    }
    let (uses, rest) = later.split_at(cut);
    Some(format!("{before}{uses}{MARK}{value}{rest}"))
}

/// The reading of `text` with an equivalent wording or with its X defined for the whole clause.
/// `read` reads a line once.
pub(super) fn other_reading(
    text: &str,
    read: impl Fn(&str) -> Option<AbilityAST>,
) -> Option<AbilityAST> {
    let line = reworded(text);
    let again = |line: &str| read(line).or_else(|| super::reword::second_reading(line, &read));
    (line != text)
        .then(|| again(&line))
        .flatten()
        .or_else(|| again(&mark(&line)?))
}

/// The same for one mode of a modal ability.
pub(super) fn mode_text(text: &str) -> Option<String> {
    let line = reworded(text);
    mark(&line).or_else(|| (line != text).then_some(line))
}

/// CR 109.5. Amounts of an event are read only where the line begins with that event.
pub(super) fn permits(text: &str) -> bool {
    // CR 107.3i. A clause that keeps its definition to itself leaves a later X without a value.
    if text.split_once(WHERE).is_some_and(|(_, after)| {
        after
            .split_once('.')
            .is_some_and(|(_, later)| names_x(later) && !later.contains(WHERE))
            && !text.contains('"')
    }) {
        return false;
    }
    [
        (
            "for each 1 life you lost",
            " this turn",
            "whenever you lose life",
        ),
        (
            "for each 1 life you gained",
            " this turn",
            "whenever you gain life",
        ),
        (
            "for each 1 life they gained",
            " this turn",
            "whenever a player gains life",
        ),
    ]
    .iter()
    .all(|(amount, period, event)| {
        text.split_once(amount)
            .is_none_or(|(_, rest)| rest.starts_with(period) || text.starts_with(event))
    })
}

/// `max(0, lhs - rhs)`: an amount is never negative (CR 107.1b).
fn at_least_zero(lhs: &Value, rhs: &Value) -> Value {
    json!({"MATH":{"op":"MAX","lhs":{"LITERAL":0},
        "rhs":{"MATH":{"op":"SUB","lhs":lhs,"rhs":rhs}}}})
}

/// CR 608.2h. A set of quantity_forms.pest, counted when the value is read.
pub(super) fn counted(text: &str) -> Option<Value> {
    let set = Core::parse(Rule::quantity_set, text).ok()?.next()?;
    if set.as_str() != text {
        return None;
    }
    let memory = |key: &str| Some(json!({"MEMORY":key}));
    let Some(inner) = set.into_inner().next() else {
        return match text {
            "1 life your opponents have lost this turn" => {
                Some(json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":{"ref":"EACH_OPPONENT"}}}}))
            }
            "opponents you attacked this turn" => memory("controller.attackedOpponents"),
            "attacking creatures" => Some(json!({"COUNT":selection::live_filter(text, false)?})),
            "counters on ~" => memory("source.counters"),
            "cards in your library" | "card in your library" => {
                Some(json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIBRARY_SIZE"}}))
            }
            _ if text.contains("discarded") => memory("controller.discardsThisTurn"),
            _ if text.contains("created") => memory("controller.tokensCreatedThisTurn"),
            // CR 702.33c. The number of times the kicker cost was paid.
            _ if text.ends_with("was kicked") => memory("costPaid.kicker"),
            _ => None,
        };
    };
    match inner.as_rule() {
        Rule::quantity_event_life => memory("event.amount"),
        // CR 603.10a. The creature is judged by how it last existed on the battlefield.
        Rule::quantity_died => {
            let noun = inner.into_inner().next()?.as_str();
            let mut filter = selection::filter(noun, false)?;
            if !selection::entails_type(&filter, "creature") && filter["pred"] != "HAS_SUBTYPE" {
                return None;
            }
            filter.as_object_mut()?.remove("zones");
            let owned = text.contains(" your graveyard ");
            let mine = if owned {
                Some(json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}))
            } else if text.contains(" your control ") || text.contains(" you controlled ") {
                Some(selection::controlled("CONTROLLER"))
            } else {
                None
            };
            if let Some(mine) = mine {
                filter = json!({"op":"AND","conditions":[filter,mine]});
            }
            Some(json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{"where":filter}}}))
        }
        Rule::quantity_cast => {
            let (kind, _) = text.split_once(" spell")?;
            let kind = kind.replace(" and ", " or ");
            let mut filter = match kind.as_str() {
                "instant or sorcery" => json!({"op":"OR","conditions":[
                    selection::typed_card("instant")?,selection::typed_card("sorcery")?]}),
                _ => selection::spell_filter(&kind)?,
            };
            filter.as_object_mut()?.remove("zones");
            let who = if text.contains(" your opponents ") {
                "EACH_OPPONENT"
            } else {
                "CONTROLLER"
            };
            Some(json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":who},"where":filter}}}))
        }
        Rule::quantity_named => {
            let group = inner.into_inner().next()?.as_str();
            let attr = [
                ("different power", "POWER"),
                ("different toughness", "TOUGHNESS"),
                ("different mana value", "MANA_VALUE"),
                ("different name", "NAME"),
                ("differently named ", "NAME"),
                ("card type", "CARD_TYPE"),
                ("color", "COLOR"),
            ]
            .into_iter()
            .find_map(|(words, attr)| text.starts_with(words).then_some(attr))?;
            let count = super::statics::collection(group)?;
            Some(json!({"DISTINCT":{"attr":attr,"selector":count.get("COUNT")?}}))
        }
        _ => None,
    }
}

/// Whether `rule` is one of the values of quantity_forms.pest.
pub(super) fn is_value(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::quantity_minus
            | Rule::quantity_plus
            | Rule::quantity_times
            | Rule::quantity_target
            | Rule::quantity_lost
            | Rule::quantity_spent
    )
}

/// Whether evaluating `v` reads an X that a cost would announce. Abilities inside it have their
/// own X (CR 107.3j).
fn reads_x(v: &Value) -> bool {
    match v {
        Value::String(s) => s == "X" || s.contains("{X}"),
        Value::Array(items) => items.iter().any(reads_x),
        Value::Object(map) => map.contains_key("xBound") || map.values().any(reads_x),
        _ => false,
    }
}

/// Puts `x` in the place of X in what a target or a filter must be like, and counts them.
fn bind_filter(v: &mut Value, x: &Value) -> usize {
    match v {
        Value::Array(items) => items.iter_mut().map(|v| bind_filter(v, x)).sum(),
        Value::Object(map) => {
            let mut found = 0;
            if map.contains_key("cmp") && map.contains_key("pred") && map["value"] == "X" {
                map.insert("value".into(), x.clone());
                found = 1;
            }
            found + map.values_mut().map(|v| bind_filter(v, x)).sum::<usize>()
        }
        _ => 0,
    }
}

/// CR 107.3i, 608.2h. The one value of X is determined at the instruction that uses it, never
/// before an earlier choice or payment.
fn define(steps: &mut Vec<Value>, x: &Value) -> Option<()> {
    let first = steps.iter().position(reads_x)?;
    let last = steps.iter().rposition(reads_x)?;
    // CR 601.2d. A division is announced, so its total has to stand in the instruction.
    if steps[first..=last]
        .iter()
        .any(|step| step["divided"] == true)
    {
        let [step] = &mut steps[first..=last] else {
            return None;
        };
        for field in ["amount", "count"] {
            if let Some(total) = step.get_mut(field) {
                bind_x(total, x);
            }
        }
        return (!reads_x(step)).then_some(());
    }
    if first == last {
        let step = &mut steps[first];
        let op = step["op"].as_str()?.to_owned();
        match op.as_str() {
            // A later ability would determine X later.
            "CREATE_DELAYED_TRIGGER" => return None,
            "MAY" | "IF" | "UNLESS" => {
                let map = step.as_object_mut()?;
                if op == "UNLESS" && map["cost"].to_string().contains("{X}") {
                    if map.contains_key("costX") {
                        return None;
                    }
                    map.insert("costX".into(), x.clone());
                    return map
                        .iter()
                        .all(|(key, v)| matches!(key.as_str(), "cost" | "costX") || !reads_x(v))
                        .then_some(());
                }
                let mut branches = 0;
                for (key, v) in map {
                    if !reads_x(v) {
                        continue;
                    }
                    if !matches!(
                        key.as_str(),
                        "body" | "then" | "else" | "ifPaid" | "ifNotPaid"
                    ) {
                        return None;
                    }
                    define(v.as_array_mut()?, x)?;
                    branches += 1;
                }
                return (branches == 1).then_some(());
            }
            // The effect itself fixes these numbers as it begins (CR 611.2c).
            "CREATE_CONTINUOUS_EFFECT" => {
                for change in step.get_mut("effects")?.as_array_mut()? {
                    for field in ["power", "toughness"] {
                        bind_x(&mut change["modification"][field], x);
                    }
                    if change["modification"]["power"].is_null() {
                        let map = change.get_mut("modification")?.as_object_mut()?;
                        map.retain(|_, v| !v.is_null());
                    }
                }
                return (!reads_x(step)).then_some(());
            }
            _ => (),
        }
    }
    if steps[first..=last]
        .iter()
        .any(|step| step.to_string().contains("\"withX\"") || nested_x(step))
    {
        return None;
    }
    let body: Vec<_> = steps.drain(first..=last).collect();
    steps.insert(
        first,
        json!({"op":"REPEAT","times":{"LITERAL":1},"withX":x,"body":body}),
    );
    Some(())
}

/// Whether an ability inside `v` reads X.
fn nested_x(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().any(nested_x),
        Value::Object(map) => {
            map.contains_key("abilityId") && reads_x(v) || map.values().any(nested_x)
        }
        _ => false,
    }
}

impl Targets {
    /// CR 107.3i. The clause of `quantity_effect`, read exactly as with an announced X, with the
    /// printed definition in the place of the announced number.
    pub(super) fn defined_quantity(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut parts = pair.into_inner();
        let body = parts.next()?;
        let value = parts.next()?;
        let start = self.slots.len();
        let mut steps = self.piece(vocab, body.as_str())?;
        let end = self.slots.len();
        let text = value.as_str();
        // A pronoun could name an object of this clause or the subject of the sentence.
        let pronoun = text.split([' ', '\'']).any(|w| {
            matches!(
                w,
                "its" | "it" | "that" | "those" | "their" | "they" | "them"
            )
        });
        if pronoun && (end > start || steps.len() != 1) {
            return None;
        }
        let x = self.expression(value, None)?;
        // CR 601.2c. A number of targets is announced, so it can't wait for the resolution.
        if self.slots.len() != end
            || self.slots[start..]
                .iter()
                .any(|s| s.get("xBound").is_some())
        {
            return None;
        }
        let mut found = 0;
        for slot in &mut self.slots[start..] {
            found += bind_filter(slot, &x);
        }
        if self.slots[start..].iter().any(reads_x) {
            return None;
        }
        if found == 0 || steps.iter().any(reads_x) {
            define(&mut steps, &x)?;
        }
        Some(steps)
    }

    /// A value of quantity_forms.pest. `source` is what "it" means, if the clause says so.
    pub(super) fn quantity_expression(
        &mut self,
        part: Pair<'_, Rule>,
        source: Option<&Value>,
    ) -> Option<Value> {
        let text = part.as_str();
        let rule = part.as_rule();
        let mut terms = part.into_inner();
        match rule {
            Rule::quantity_minus | Rule::quantity_plus => {
                let mut read = || {
                    let term = terms.next()?;
                    if term.as_rule() == Rule::quantity_number {
                        literal(term.into_inner().next()?)
                    } else {
                        self.expression(term, source)
                    }
                };
                let (lhs, rhs) = (read()?, read()?);
                Some(if rule == Rule::quantity_minus {
                    at_least_zero(&lhs, &rhs)
                } else {
                    json!({"MATH":{"op":"ADD","lhs":lhs,"rhs":rhs}})
                })
            }
            Rule::quantity_times => {
                let n = match terms.next()?.as_str() {
                    "twice " => 2,
                    "three times " => 3,
                    _ => 4,
                };
                let value = self.expression(terms.next()?, source)?;
                Some(json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":value}}))
            }
            Rule::quantity_target => {
                let (name, stat) = text.rsplit_once("'s ")?;
                let mut object = self.reference(name)?;
                (object["ref"] == "TARGET").then_some(())?;
                object["attr"] = json!(stat.replace(' ', "_").to_ascii_uppercase());
                Some(json!({"ATTR":object}))
            }
            Rule::quantity_lost => {
                let who = if text.contains(" your opponents ") {
                    "EACH_OPPONENT"
                } else {
                    "CONTROLLER"
                };
                let query = if text.contains(" gained ") {
                    "LIFE_GAINED_THIS_TURN"
                } else {
                    "LIFE_LOST_THIS_TURN"
                };
                Some(json!({"HISTORY":{query:{"player":{"ref":who}}}}))
            }
            Rule::quantity_spent => {
                let subject = match source {
                    Some(source) => source.clone(),
                    None => self.reference("it")?,
                };
                subject.get("ref")?;
                if text.contains(" colors ") {
                    super::statics::spent_colors(&subject)
                } else {
                    Some(json!({"HISTORY":{"MANA_SPENT_TO_CAST":subject}}))
                }
            }
            _ => None,
        }
    }
}

/// CR 608.2h. What happened to `player` this turn, for a value of `quantity_history`.
pub(super) fn history(text: &str, player: &Value) -> Option<Value> {
    let query = if text.ends_with(" lost this turn") {
        "LIFE_LOST_THIS_TURN"
    } else if text.ends_with(" gained this turn") {
        "LIFE_GAINED_THIS_TURN"
    } else {
        "CARDS_DRAWN_THIS_TURN"
    };
    // "The life they've drawn" says nothing.
    (text.contains(" cards ") == (query == "CARDS_DRAWN_THIS_TURN")).then_some(())?;
    Some(json!({"HISTORY":{query:{"player":player}}}))
}
