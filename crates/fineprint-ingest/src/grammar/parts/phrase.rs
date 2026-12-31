// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The parts of a sentence: who, what, how many and under which condition.
//!
//! Each part has one reading for every sentence. A part that the grammar knows is read by the
//! grammar in a plain sentence of its own; the additions here are for the rest.

use super::blank;
use super::results::{self, Found};
use super::{Reader, Scope};
use crate::grammar::{selection, semantic};
use serde_json::{Value, json};

/// The parts of one step, while it is read.
pub(super) struct Parts<'r, 'a> {
    pub(super) reader: &'r Reader<'a>,
    pub(super) scope: Scope,
    /// The targets of this step, numbered from `first`.
    pub(super) targets: Vec<Value>,
    first: usize,
    /// The player that acts, for "they" and "their".
    pub(super) actor: Value,
    /// Whether every player or opponent acts.
    pub(super) each: bool,
}

/// Objects that a step acts on.
#[derive(Clone, Debug)]
pub(super) struct Objects {
    /// A reference, or a filter for objects that nobody chooses yet.
    pub(super) selector: Value,
    /// How many of the filter's objects the acting player chooses; none for all of them.
    pub(super) choose: Option<(Value, Option<Value>)>,
    pub(super) many: bool,
    pub(super) random: bool,
    pub(super) zone: Option<&'static str>,
}

const ZONES: [(&str, &str); 4] = [
    ("graveyard", "GRAVEYARD"),
    ("hand", "HAND"),
    ("library", "LIBRARY"),
    ("exile", "EXILE"),
];

/// A whole number in words or digits, or X.
pub(super) fn number(text: &str) -> Option<Value> {
    if text == "x" {
        return Some(json!("X"));
    }
    semantic::quantity(text).map(|n| json!({"LITERAL":n}))
}

pub(super) fn all(mut conditions: Vec<Value>) -> Value {
    match conditions.len() {
        0 => json!({"pred":"IS_CARD_OR_TOKEN"}),
        1 => conditions.remove(0),
        _ => json!({"op":"AND","conditions":conditions}),
    }
}

/// The conditions of a filter without its zones.
fn conditions(selector: &Value) -> Vec<Value> {
    let mut inner = selector.clone();
    if let Some(map) = inner.as_object_mut() {
        map.remove("zones");
        if map.is_empty() {
            return Vec::new();
        }
    }
    if inner["op"] == "AND"
        && let Some(items) = inner["conditions"].as_array()
    {
        return items.clone();
    }
    vec![inner]
}

pub(super) fn filter(zone: &str, conditions: Vec<Value>) -> Value {
    let mut out = all(conditions);
    out["zones"] = json!([zone]);
    out
}

fn not(p: Value) -> Value {
    json!({"op":"NOT","condition":p})
}

fn with(reference: &Value, key: &str, value: Value) -> Value {
    let mut out = reference.clone();
    out[key] = value;
    out
}

impl<'r, 'a> Parts<'r, 'a> {
    pub(super) fn new(reader: &'r Reader<'a>, scope: &Scope) -> Self {
        Self {
            reader,
            scope: scope.clone(),
            targets: Vec::new(),
            first: 0,
            actor: scope
                .actor
                .clone()
                .unwrap_or_else(|| json!({"ref":"CONTROLLER"})),
            each: false,
        }
    }

    fn slot(&mut self, selector: Value, min: Value, max: Option<Value>) -> Value {
        let slot = self.first + self.targets.len();
        let number = |v: Value| v.get("LITERAL").cloned().unwrap_or(v);
        let mut target = json!({"slot":slot,"selector":selector,"min":number(min)});
        if let Some(max) = max {
            target["max"] = number(max);
        }
        self.targets.push(target);
        json!({"ref":"TARGET","slot":slot})
    }

    /// The object that words such as "it" or "that creature" name.
    fn named(&self, phrase: &str) -> Option<Found> {
        if let Some(found) = results::exact(phrase, &self.scope.found) {
            return Some(found);
        }
        // Words for something that an earlier step did never mean the event.
        if self.scope.names > 0 {
            return None;
        }
        // The event of the trigger condition, or a permanent that this one is attached to.
        let effect = self.reader.plain(&format!("exile {phrase}"))?;
        let ([step], []) = (effect.effect.as_slice(), effect.targets.as_slice()) else {
            return None;
        };
        let objects = &step["objects"];
        (step["op"] == "MOVE" && objects["ref"].is_string() && objects["zones"].is_null()).then(
            || Found {
                reference: objects.clone(),
                before: None,
                player: false,
                many: phrase.starts_with("those ") || phrase == "them",
                zone: None,
                words: phrase.to_owned(),
                count: None,
            },
        )
    }

    /// A player or a group of players.
    pub(super) fn player(&mut self, text: &str) -> Option<Value> {
        if text.contains(',') {
            return None;
        }
        let simple = match text {
            "you" => json!({"ref":"CONTROLLER"}),
            "each player" | "players" | "all players" => json!({"players":"ALL_PLAYERS"}),
            "each opponent" | "your opponents" | "opponents" => json!({"ref":"EACH_OPPONENT"}),
            "each other player" => json!({"players":"OTHER_PLAYERS"}),
            "they" | "their" if self.actor != json!({"ref":"CONTROLLER"}) => self.actor.clone(),
            "target player" => self.slot(
                json!({"pred":"IS_PLAYER"}),
                json!({"LITERAL":1}),
                Some(json!({"LITERAL":1})),
            ),
            "target opponent" => self.slot(
                json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"}]}),
                json!({"LITERAL":1}),
                Some(json!({"LITERAL":1})),
            ),
            _ => Value::Null,
        };
        if !simple.is_null() {
            return Some(simple);
        }
        for (role, reference) in [("controller", "CONTROLLER_OF"), ("owner", "OWNER_OF")] {
            if let Some(object) = text.strip_suffix(role).and_then(|t| t.strip_suffix(' ')) {
                let object = if object == "its" {
                    "it"
                } else {
                    object.strip_suffix("'s")?
                };
                let found = self.named(object)?;
                (!found.many).then_some(())?;
                return Some(json!({"ref":reference,"of":found.before.unwrap_or(found.reference)}));
            }
        }
        if let Some(found) = results::exact_player(text, &self.scope.found) {
            return Some(found.reference);
        }
        let reading = self.reader.plain(&format!("{text} draws a card"))?;
        let ([step], []) = (reading.effect.as_slice(), reading.targets.as_slice()) else {
            return None;
        };
        (step["op"] == "DRAW" && step["count"] == json!({"LITERAL":1}))
            .then(|| step["player"].clone())
    }

    /// The conditions that a description puts on an object, and its zone.
    pub(super) fn description(
        &mut self,
        text: &str,
        many: bool,
    ) -> Option<(Vec<Value>, Option<&'static str>)> {
        let text = text.trim();
        for joint in [" from among ", " among "] {
            if let Some((what, group)) = text.split_once(joint)
                && let Some(found) = results::exact(group, &self.scope.found).or_else(|| {
                    results::exact(
                        group.strip_prefix("the ").unwrap_or(group),
                        &self.scope.found,
                    )
                })
                && found.many
                && !found.reference.is_null()
            {
                let mut list = vec![with(&found.reference, "pred", json!("SAME_AS"))];
                list.extend(self.kind(what, many, true)?);
                return Some((list, Some(found.zone?)));
            }
        }
        for (end, zone) in [
            ("graveyard", "GRAVEYARD"),
            ("hand", "HAND"),
            ("library", "LIBRARY"),
            ("graveyards", "GRAVEYARD"),
        ] {
            let Some(rest) = text.strip_suffix(end).and_then(|t| t.strip_suffix(' ')) else {
                continue;
            };
            let (what, whose) = rest
                .rsplit_once(" from ")
                .or_else(|| rest.rsplit_once(" in "))?;
            let owner = match whose {
                "a" | "any" | "all" => None,
                "your" => Some(json!({"ref":"CONTROLLER"})),
                "their" | "his or her" => Some(self.actor.clone()),
                "an opponent's" | "your opponents'" | "each opponent's" => {
                    Some(json!({"ref":"EACH_OPPONENT"}))
                }
                _ => {
                    let who = whose.strip_suffix("'s")?;
                    Some(self.player(who)?)
                }
            };
            // Words for the battlefield can't describe cards in another zone.
            (!what.contains(" control")).then_some(())?;
            let mut list = Vec::new();
            if let Some(player) = owner {
                list.push(json!({"pred":"OWNED_BY","player":player}));
            }
            list.extend(self.kind(what, many, true)?);
            return Some((list, Some(zone)));
        }
        if let Some(what) = text
            .strip_suffix(" exiled with ~")
            .or_else(|| text.strip_suffix(" exiled by ~"))
        {
            let _ = what;
            return None;
        }
        Some((self.kind(text, many, false)?, None))
    }

    /// The conditions of a noun with what stands around it.
    fn kind(&mut self, text: &str, many: bool, card: bool) -> Option<Vec<Value>> {
        // The list belongs to the words before it.
        if let Some(at) = text.find(" that's ")
            && text[at..].contains(", or ")
        {
            let extra = self.quality(text[at..].trim_start())?;
            let mut list = self.kind(&text[..at], many, card)?;
            list.push(extra);
            return Some(list);
        }
        if let Some(list) = self.known(text, many, card) {
            return Some(list);
        }
        // "A creature you control or a land with [quality]": each has words of its own.
        for joint in [" or a ", " or an "] {
            if let Some((a, b)) = text.split_once(joint) {
                if a.contains(',') || a.ends_with(" blocking") {
                    continue;
                }
                let (a, b) = (self.kind(a, many, card)?, self.kind(b, many, card)?);
                return Some(vec![json!({"op":"OR","conditions":[all(a),all(b)]})]);
            }
        }
        // What stands behind the noun, from the end.
        let mut cuts: Vec<usize> = [
            " with ",
            " without ",
            " that ",
            " you ",
            " an ",
            " they ",
            " other than ",
            " of ",
            " its ",
            " target ",
            " defending ",
            " blocking ",
            " blocked ",
            " attached ",
        ]
        .iter()
        .flat_map(|w| text.match_indices(w).map(|(at, _)| at))
        .collect();
        cuts.sort_unstable();
        for at in cuts.into_iter().rev() {
            if let Some(extra) = self.quality(text[at..].trim_start())
                && let Some(mut list) = self.kind(&text[..at], many, card)
            {
                list.push(extra);
                return Some(list);
            }
        }
        // "A artifact or creature you control": the words behind apply to both.
        for joint in [" and/or ", " or ", " and "] {
            if let Some((a, b)) = text.split_once(joint) {
                // A spell and a permanent are in different zones.
                if a.ends_with("spell") != b.ends_with("spell") {
                    continue;
                }
                // "A creature and a land" are two objects.
                if joint == " and " && !many
                    || joint == " and/or " && ["a ", "an "].iter().any(|w| b.starts_with(w))
                {
                    continue;
                }
                let b = b
                    .strip_prefix("a ")
                    .or_else(|| b.strip_prefix("an "))
                    .unwrap_or(b);
                let ending = if card && !a.ends_with("card") && !a.ends_with("cards") {
                    if many { " cards" } else { " card" }
                } else {
                    ""
                };
                let (a, b) = (
                    self.known(&format!("{a}{ending}"), many, card)?,
                    self.kind(b, many, card)?,
                );
                return Some(vec![json!({"op":"OR","conditions":[all(a),all(b)]})]);
            }
        }
        None
    }

    /// A description that the grammar knows.
    fn known(&self, text: &str, many: bool, card: bool) -> Option<Vec<Value>> {
        if card || text.ends_with("card") || text.ends_with("cards") {
            let one = text
                .strip_suffix("cards")
                .or_else(|| text.strip_suffix("card"))?
                .trim_end();
            let plain = selection::typed_card(one)?;
            return Some(conditions(&plain));
        }
        if let Some(kind) = text
            .strip_suffix("spells")
            .filter(|_| many)
            .or_else(|| text.strip_suffix("spell").filter(|_| !many))
        {
            let reading = self.reader.plain(&format!("counter target {kind}spell"))?;
            let ([step], [target]) = (reading.effect.as_slice(), reading.targets.as_slice()) else {
                return None;
            };
            return (step["op"] == "COUNTER_SPELL"
                && target["selector"]["zones"] == json!(["STACK"]))
            .then(|| conditions(&target["selector"]));
        }
        let sentence = if many {
            format!("destroy all {text}")
        } else {
            format!("destroy target {text}")
        };
        let reading = self.reader.plain(&sentence)?;
        let [step] = reading.effect.as_slice() else {
            return None;
        };
        let selector = if many {
            reading.targets.is_empty().then_some(&step["objects"])?
        } else {
            let [target] = reading.targets.as_slice() else {
                return None;
            };
            // "Creature and each other creature" says more than the target.
            (step["objects"] == json!({"ref":"TARGET","slot":0})).then_some(())?;
            &target["selector"]
        };
        (step["op"] == "DESTROY" && selector["zones"] == json!(["BATTLEFIELD"]))
            .then(|| conditions(selector))
    }

    /// What stands behind a noun.
    fn quality(&mut self, text: &str) -> Option<Value> {
        let own = |player: Value| json!({"pred":"CONTROLLED_BY","player":player});
        for (end, make) in [
            (" controls", true),
            (" control", true),
            (" owns", false),
            (" own", false),
        ] {
            if let Some(who) = text.strip_suffix(end) {
                let (who, negated) = match who.strip_suffix(" don't") {
                    Some(who) => (who, true),
                    None => (who, false),
                };
                if who.contains(' ') && who.split(' ').count() > 4 {
                    return None;
                }
                let who = match who {
                    "an opponent" => json!({"ref":"EACH_OPPONENT"}),
                    _ => self.player(who)?,
                };
                let is = if make {
                    own(who)
                } else {
                    json!({"pred":"OWNED_BY","player":who})
                };
                return Some(if negated { not(is) } else { is });
            }
        }
        if let Some(rest) = text.strip_prefix("other than ") {
            let found = if rest == "~" {
                json!({"ref":"SELF"})
            } else {
                self.named(rest)?.reference
            };
            return Some(not(with(&found, "pred", json!("SAME_AS"))));
        }
        if let Some(rest) = text
            .strip_prefix("that shares ")
            .or_else(|| text.strip_prefix("that share "))
        {
            let (what, whom) = rest.split_once(" with ")?;
            let attr = selection::shared_attr(what)?;
            let whom = if whom == "~" {
                json!({"ref":"SELF"})
            } else {
                self.named(whom)?.reference
            };
            return Some(json!({"pred":"SHARES","attr":attr,"with":whom}));
        }
        if let Some(whom) = text.strip_prefix("with the same name as ") {
            let whom = self.named(whom)?.reference;
            return Some(json!({"pred":"SHARES","attr":"NAME","with":whom}));
        }
        if let Some(rest) = text.strip_prefix("with ") {
            for (word, pred) in [
                ("mana value ", "MANA_VALUE"),
                ("power ", "POWER"),
                ("toughness ", "TOUGHNESS"),
            ] {
                if let Some(test) = rest.strip_prefix(word) {
                    let (cmp, value) = self.compared(test)?;
                    return Some(json!({"pred":pred,"cmp":cmp,"value":value}));
                }
            }
            return selection::value_constraint(rest);
        }
        if let Some(rest) = text.strip_prefix("without ") {
            return selection::value_constraint(rest).map(not);
        }
        if let Some(rest) = text
            .strip_prefix("that's ")
            .or_else(|| text.strip_prefix("that is "))
            .or_else(|| text.strip_prefix("that are "))
        {
            return self.property(rest);
        }
        if let Some(rest) = text
            .strip_prefix("that isn't ")
            .or_else(|| text.strip_prefix("that aren't "))
        {
            return self.property(rest).map(not);
        }
        None
    }

    /// "3 or less", "less than or equal to its power".
    fn compared(&mut self, text: &str) -> Option<(&'static str, Value)> {
        for (word, cmp) in [
            ("less than or equal to ", "LE"),
            ("greater than or equal to ", "GE"),
            ("less than ", "LT"),
            ("greater than ", "GT"),
            ("equal to ", "EQ"),
        ] {
            if let Some(rest) = text.strip_prefix(word) {
                return Some((cmp, self.amount(rest)?));
            }
        }
        for (word, cmp) in [
            (" or less", "LE"),
            (" or greater", "GE"),
            (" or more", "GE"),
        ] {
            if let Some(rest) = text.strip_suffix(word) {
                return Some((cmp, self.amount(rest)?));
            }
        }
        Some(("EQ", number(text)?))
    }

    /// What stands after "it's": an adjective or a kind of object.
    pub(super) fn property(&mut self, text: &str) -> Option<Value> {
        let text = text.strip_prefix("still ").unwrap_or(text);
        // "an artifact, creature, or enchantment"
        if let Some((first, last)) = text.split_once(", or ") {
            let mut list = Vec::new();
            for word in first.split(", ").chain([last]) {
                let word = ["a ", "an "]
                    .iter()
                    .find_map(|w| word.strip_prefix(w))
                    .unwrap_or(word);
                (!word.contains(' ')).then_some(())?;
                list.push(all(self.known(word, false, false)?));
            }
            return Some(json!({"op":"OR","conditions":list}));
        }
        let state = match text {
            "tapped" | "untapped" | "attacking" | "blocking" | "blocked" | "unblocked" => {
                Some(json!({"pred":text.to_ascii_uppercase()}))
            }
            "face down" => Some(json!({"pred":"FACE_DOWN"})),
            "face up" => Some(json!({"pred":"FACE_UP"})),
            "colorless" => Some(json!({"pred":"IS_COLORLESS"})),
            "multicolored" => Some(json!({"pred":"IS_MULTICOLORED"})),
            "legendary" => Some(json!({"pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}})),
            "a token" => Some(json!({"pred":"IS_TOKEN"})),
            "white" | "blue" | "black" | "red" | "green" => {
                Some(json!({"pred":"HAS_COLOR","value":{"name":text}}))
            }
            "enchanted" | "equipped" | "modified" => {
                Some(json!({"pred":"HAS_DESIGNATION","kind":text.to_ascii_uppercase()}))
            }
            _ => None,
        };
        if state.is_some() {
            return state;
        }
        if let Some(rest) = text.strip_prefix("not ") {
            return self.property(rest).map(not);
        }
        let noun = text
            .strip_prefix("a ")
            .or_else(|| text.strip_prefix("an "))?;
        self.kind(noun, false, noun.ends_with("card")).map(all)
    }

    /// The objects that a phrase names.
    pub(super) fn objects(&mut self, text: &str) -> Option<Objects> {
        let one = json!({"LITERAL":1});
        let moved;
        let (text, random) = if let Some(rest) = text.strip_suffix(" at random") {
            (rest, true)
        } else if text.contains(" at random from ") {
            moved = text.replacen(" at random", "", 1);
            (moved.as_str(), true)
        } else {
            (text, false)
        };
        // "One of them"
        for (words, limit) in [("up to ", true), ("any number of ", true), ("", false)] {
            let Some(rest) = text.strip_prefix(words) else {
                continue;
            };
            let (count, group) = if words == "any number of " {
                (None, rest)
            } else {
                let Some((count, group)) = rest.split_once(" of ") else {
                    continue;
                };
                let Some(count) = number(count) else {
                    continue;
                };
                (Some(count), group)
            };
            if let Some(found) = results::exact(group, &self.scope.found)
                && found.many
                && !found.reference.is_null()
            {
                let zone = found.zone?;
                return Some(Objects {
                    selector: filter(zone, vec![with(&found.reference, "pred", json!("SAME_AS"))]),
                    many: count != Some(one.clone()),
                    choose: Some((
                        if limit {
                            json!({"LITERAL":0})
                        } else {
                            count.clone()?
                        },
                        count,
                    )),
                    random,
                    zone: Some(zone),
                });
            }
        }
        let text = text
            .strip_suffix(" of their choice")
            .or_else(|| text.strip_suffix(" of your choice"))
            .unwrap_or(text);
        if text == "~" {
            return Some(Objects {
                selector: json!({"ref":"SELF"}),
                choose: None,
                many: false,
                random: false,
                zone: None,
            });
        }
        let back = ["it", "them", "they"].contains(&text)
            || ["that ", "those ", "the ", "enchanted ", "equipped "]
                .iter()
                .any(|w| text.starts_with(w));
        if back && !random {
            let found = self.named(text)?;
            (!found.reference.is_null()).then_some(())?;
            return Some(Objects {
                selector: found.reference,
                choose: None,
                many: found.many,
                random: false,
                zone: found.zone,
            });
        }
        let (limit, rest) = match text.strip_prefix("up to ") {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (count, rest, open) = if let Some(rest) = rest.strip_prefix("any number of ") {
            (None, rest, true)
        } else if let Some(rest) = rest.strip_prefix("one or more ") {
            return self.some(rest, random);
        } else {
            let (word, rest) = rest.split_once(' ')?;
            match word {
                "all" => {
                    if limit || random {
                        return None;
                    }
                    let (mut list, zone) = self.others(rest, true)?;
                    let zone = zone.unwrap_or("BATTLEFIELD");
                    let selector = filter(zone, std::mem::take(&mut list));
                    return Some(Objects {
                        selector,
                        choose: None,
                        many: true,
                        random: false,
                        zone: Some(zone),
                    });
                }
                "each" => {
                    if limit || random {
                        return None;
                    }
                    let (list, zone) = self.others(rest, false)?;
                    let zone = zone.unwrap_or("BATTLEFIELD");
                    return Some(Objects {
                        selector: filter(zone, list),
                        choose: None,
                        many: true,
                        random: false,
                        zone: Some(zone),
                    });
                }
                "a" | "an" => (Some(one.clone()), rest, false),
                "target" | "another" => (Some(one.clone()), text, false),
                _ => (Some(number(word)?), rest, false),
            }
        };
        let many = count != Some(one.clone());
        let (other, rest) = match rest
            .strip_prefix("another ")
            .or_else(|| rest.strip_prefix("other "))
        {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        if other && self.scope.found.iter().any(|f| !f.player) {
            return None;
        }
        let (target, rest) = match rest.strip_prefix("target ") {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let plural = many && !(limit && count == Some(one.clone()));
        let (mut list, zone) = self.others(rest, plural)?;
        if other {
            list.push(not(json!({"pred":"SAME_AS","ref":"SELF"})));
        }
        let min = if limit || open {
            json!({"LITERAL":0})
        } else {
            count.clone()?
        };
        let zone = zone.unwrap_or("BATTLEFIELD");
        if target {
            (!random).then_some(())?;
            let selector = self.slot(filter(zone, list), min, count);
            return Some(Objects {
                selector,
                choose: None,
                many,
                random: false,
                zone: Some(zone),
            });
        }
        Some(Objects {
            selector: filter(zone, list),
            choose: Some((min, count)),
            many,
            random,
            zone: Some(zone),
        })
    }

    fn some(&mut self, rest: &str, random: bool) -> Option<Objects> {
        let (list, zone) = self.others(rest, true)?;
        let zone = zone.unwrap_or("BATTLEFIELD");
        Some(Objects {
            selector: filter(zone, list),
            choose: Some((json!({"LITERAL":1}), None)),
            many: true,
            random,
            zone: Some(zone),
        })
    }

    fn others(&mut self, text: &str, many: bool) -> Option<(Vec<Value>, Option<&'static str>)> {
        let (text, other) = match text.strip_prefix("other ") {
            Some(rest) => (rest, true),
            None => (text, false),
        };
        // Other than what an earlier step names, or than this one.
        if other && self.scope.found.iter().any(|f| !f.player) {
            return None;
        }
        let (mut list, zone) = self.description(text, many)?;
        if other {
            list.push(not(json!({"pred":"SAME_AS","ref":"SELF"})));
        }
        Some((list, zone))
    }

    /// A number that the instructions work out.
    pub(super) fn amount(&mut self, text: &str) -> Option<Value> {
        if let Some(n) = number(text) {
            return Some(n);
        }
        for attr in ["power", "toughness", "mana value"] {
            if let Some(whose) = text
                .strip_prefix("the ")
                .and_then(|t| t.strip_prefix(attr))
                .and_then(|t| t.strip_prefix(" of "))
            {
                return self.amount(&format!("{whose}'s {attr}"));
            }
        }
        let math = |op: &str, a: Value, b: Value| json!({"MATH":{"op":op,"lhs":a,"rhs":b}});
        for (word, op) in [
            (", rounded up", "DIV_CEIL"),
            (", rounded down", "DIV_FLOOR"),
        ] {
            if let Some(rest) = text
                .strip_suffix(word)
                .and_then(|t| t.strip_prefix("half "))
            {
                let value = self.amount(rest)?;
                return Some(math(op, value, json!({"LITERAL":2})));
            }
        }
        if let Some(rest) = text.strip_prefix("twice ") {
            let value = self.amount(rest)?;
            return Some(math("MUL", json!({"LITERAL":2}), value));
        }
        if let Some((a, b)) = text.split_once(" plus ") {
            let (a, b) = (self.amount(a)?, self.amount(b)?);
            return Some(math("ADD", a, b));
        }
        for (word, attr) in [
            ("power", "POWER"),
            ("toughness", "TOUGHNESS"),
            ("mana value", "MANA_VALUE"),
        ] {
            let Some(whose) = text.strip_suffix(word).and_then(|t| t.strip_suffix(' ')) else {
                continue;
            };
            let object = match whose {
                "its" => "it",
                "~'s" => {
                    return Some(json!({"ATTR":{"ref":"SELF","attr":attr}}));
                }
                _ => whose.strip_suffix("'s")?,
            };
            if ["that ", "the "].iter().any(|w| object.starts_with(w)) || object == "it" {
                let found = self.named(object)?;
                (!found.many).then_some(())?;
                let reference = found.before.unwrap_or(found.reference);
                return Some(json!({"ATTR":with(&reference, "attr", json!(attr))}));
            }
            return None;
        }
        if let Some(rest) = text.strip_prefix("the number of ") {
            if let Some((kind, whom)) = rest.split_once(" counters on ")
                && !kind.contains(' ')
            {
                let whom = if whom == "~" {
                    json!({"ref":"SELF"})
                } else {
                    let found = self.named(whom)?;
                    (!found.many).then_some(found.before.unwrap_or(found.reference))?
                };
                return Some(json!({"ATTR":with(&whom, "attr", json!({"COUNTERS":kind}))}));
            }
            if let Some(count) = self.tally(rest) {
                return Some(count);
            }
        }
        // Whatever the grammar can count.
        let reading = self
            .reader
            .plain(&format!("you gain life equal to {text}"))?;
        let ([step], []) = (reading.effect.as_slice(), reading.targets.as_slice()) else {
            return None;
        };
        (step["op"] == "GAIN_LIFE" && step["player"] == json!({"ref":"CONTROLLER"}))
            .then(|| step["amount"].clone())
    }

    /// The number of the objects that `text` describes, in the plural.
    pub(super) fn tally(&mut self, text: &str) -> Option<Value> {
        if text.ends_with(" this way") {
            return self.moved(text, true);
        }
        let (list, zone) = self.others(text, true)?;
        Some(json!({"COUNT":filter(zone.unwrap_or("BATTLEFIELD"), list)}))
    }

    /// How many of a kind the last step acted on.
    fn moved(&mut self, text: &str, many: bool) -> Option<Value> {
        let (found, kind) = results::this_way(text, &self.scope.found)?;
        let stem = kind.strip_suffix('s').unwrap_or(kind);
        if matches!(stem, "card" | "token" | "permanent" | "") || found.words.ends_with(kind) {
            return found.count;
        }
        let mut list = self.kind(kind, many, kind.contains("card"))?;
        (kind.contains("card") && !found.reference.is_null()).then_some(())?;
        list.push(with(&found.reference, "pred", json!("SAME_AS")));
        Some(json!({"COUNT":filter(found.zone?, list)}))
    }

    /// "For each [object]", in the singular.
    pub(super) fn per(&mut self, text: &str) -> Option<Value> {
        if text.ends_with(" this way") {
            return self.moved(text, false);
        }
        let blank = self.reader.plain(&format!("draw a card for each {text}"));
        if let Some(reading) = blank
            && let ([step], []) = (reading.effect.as_slice(), reading.targets.as_slice())
            && step["op"] == "DRAW"
        {
            return Some(step["count"].clone());
        }
        let (list, zone) = self.others(text, false)?;
        Some(json!({"COUNT":filter(zone.unwrap_or("BATTLEFIELD"), list)}))
    }

    /// Whether something is so.
    pub(super) fn condition(&mut self, text: &str) -> Option<Value> {
        let reading = self.reader.plain(&format!("if {text}, {}", blank::REST));
        if let Some(reading) = reading
            && let ([step], []) = (reading.effect.as_slice(), reading.targets.as_slice())
            && step["op"] == "IF"
            && step["else"].is_null()
            && blank::rests(&step["then"]) == 1
            && step["then"].as_array().is_some_and(|a| a.len() == 1)
        {
            return Some(step["cond"].clone());
        }
        for (joint, op) in [(" and ", "AND"), (" or ", "OR")] {
            if let Some((a, b)) = text.split_once(joint)
                && let (Some(a), Some(b)) = (self.condition(a), self.condition(b))
            {
                return Some(json!({"op":op,"conditions":[a,b]}));
            }
        }
        self.about(text)
    }

    /// A test of something that an earlier step names.
    fn about(&mut self, text: &str) -> Option<Value> {
        let some = |selector: Value| json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":selector},"rhs":{"LITERAL":1}});
        // "A creature was destroyed this way."
        if let Some(rest) = text.strip_suffix(" this way") {
            for verb in [" was ", " were ", " is ", " are "] {
                if let Some((what, _)) = rest.rsplit_once(verb) {
                    let last = self.scope.found.last().filter(|f| !f.player)?.clone();
                    let what = what
                        .strip_prefix("a ")
                        .or_else(|| what.strip_prefix("an "))
                        .or_else(|| what.strip_prefix("one or more "))?;
                    let many = text.starts_with("one or more ");
                    let mut list = self.kind(what, many, what.contains("card"))?;
                    list.push(with(&last.reference, "pred", json!("SAME_AS")));
                    return Some(some(filter(last.zone?, list)));
                }
            }
            return None;
        }
        for (verb, past) in [
            ("'s ", false),
            (" is ", false),
            (" was ", true),
            (" isn't ", false),
            (" wasn't ", true),
        ] {
            let Some((who, what)) = text.split_once(verb) else {
                continue;
            };
            let found = self.named(who)?;
            (!found.many).then_some(())?;
            let property = self.property(what)?;
            let reference = if past {
                found.before.clone().unwrap_or(found.reference.clone())
            } else {
                found.reference.clone()
            };
            if past && found.before.is_some() {
                return None;
            }
            let zone = found.zone?;
            let test = some(filter(
                zone,
                vec![with(&reference, "pred", json!("SAME_AS")), property],
            ));
            return Some(if verb.contains("n't") {
                not(test)
            } else {
                test
            });
        }
        // "Its power is 4 or greater" and "you have more life than ..." compare two numbers.
        if let Some((a, b)) = text.split_once(" is ")
            && let Some(lhs) = self.amount(a)
        {
            let (cmp, rhs) = self.compared(b)?;
            return Some(json!({"pred":"COMPARE","cmp":cmp,"lhs":lhs,"rhs":rhs}));
        }
        None
    }
}

/// The zone that a phrase such as "your hand" names, and whose it is.
pub(super) fn zone_of(text: &str) -> Option<(&str, &'static str)> {
    let (whose, word) = text.rsplit_once(' ')?;
    ZONES
        .iter()
        .find(|(name, _)| word == *name || word.strip_suffix('s') == Some(*name))
        .map(|(_, zone)| (whose, *zone))
}
