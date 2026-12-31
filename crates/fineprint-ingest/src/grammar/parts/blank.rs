// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The blanks: phrases that stand for a part, and what the grammar makes of them.

use super::Reading;
use super::results::Found;
use serde_json::{Value, json};

/// Stands for the instructions that follow a condition or a choice.
pub(super) const REST: &str = "you gain 977 life";
/// Nouns that stand for a description. A blank takes one that its sentence doesn't use.
const NOUNS: [(&str, &str); 4] = [
    ("giraffe", "Giraffe"),
    ("porcupine", "Porcupine"),
    ("ferret", "Ferret"),
    ("camel", "Camel"),
];
/// Numbers that stand for an amount.
const NUMBERS: [i64; 3] = [961, 963, 967];
/// Marks a target slot that already has its number in the whole ability.
pub(super) const HELD: &str = "HELD_TARGET";

/// A noun for a blank in `text`.
pub(super) fn noun(text: &str) -> Option<&'static str> {
    NOUNS
        .iter()
        .map(|(word, _)| *word)
        .find(|word| !text.contains(word))
}

/// A number for a blank in `text`.
pub(super) fn number(text: &str) -> Option<i64> {
    NUMBERS.into_iter().find(|n| !text.contains(&n.to_string()))
}

pub(super) fn rest() -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":977}})
}

fn kind(noun: &str) -> Value {
    let name = NOUNS
        .iter()
        .find(|(word, _)| *word == noun)
        .map_or("", |(_, name)| *name);
    json!({"pred":"HAS_SUBTYPE","value":{"name":name}})
}

fn count(value: &Value, part: &Value) -> usize {
    if value == part {
        return 1;
    }
    match value {
        Value::Array(items) => items.iter().map(|v| count(v, part)).sum(),
        Value::Object(map) => map.values().map(|v| count(v, part)).sum(),
        _ => 0,
    }
}

/// How often the blank for the following instructions occurs.
pub(super) fn rests(value: &Value) -> usize {
    count(value, &rest())
}

/// Whether no blank is left.
pub(super) fn settled(effect: &[Value]) -> bool {
    !effect.iter().any(|v| {
        let text = v.to_string();
        text.contains("977")
            || NUMBERS.iter().any(|n| text.contains(&n.to_string()))
            || NOUNS
                .iter()
                .any(|(_, name)| text.contains(&format!("\"{name}\"")))
    })
}

/// "Whenever a creature attacks, [...] each other creature that shares a color with it": what the
/// others are compared with is what they are others of.
pub(super) fn others(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(others),
        Value::Object(map) => {
            if let Some(Value::Array(list)) = map.get_mut("conditions") {
                let subject = list
                    .iter()
                    .find(|v| v["pred"] == "SHARES" && v["with"]["ref"] == "BOUND")
                    .map(|v| v["with"].clone());
                if let Some(mut subject) = subject {
                    subject["pred"] = json!("SAME_AS");
                    let own = json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}});
                    for v in list.iter_mut().filter(|v| **v == own) {
                        v["condition"] = subject.clone();
                    }
                }
            }
            // "It gets +1/+1 for each other [object]"
            if let Some(subject) = map.get("affected").filter(|v| v["ref"] == "BOUND").cloned()
                && let Some(change) = map.get_mut("modification")
            {
                let mut same = subject;
                same["pred"] = json!("SAME_AS");
                let other = json!({"op":"NOT","condition":same});
                put_other(change, &other);
            }
            map.values_mut().for_each(others);
        }
        _ => {}
    }
}

/// Puts `other` in the place of "other than this object".
fn put_other(value: &mut Value, other: &Value) {
    if *value == json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}) {
        *value = other.clone();
        return;
    }
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| put_other(v, other)),
        Value::Object(map) => map.values_mut().for_each(|v| put_other(v, other)),
        _ => {}
    }
}

/// Whether every target that a reading uses is declared by the ability around it.
pub(super) fn aimed(value: &Value, slots: usize) -> bool {
    match value {
        Value::Array(items) => items.iter().all(|v| aimed(v, slots)),
        Value::Object(map) => {
            let own = map.contains_key("effect") || map.contains_key("effects");
            let slots = match map.get("targets") {
                Some(Value::Array(targets)) => targets.len(),
                _ if own && map.contains_key("abilityId") => 0,
                _ => slots,
            };
            let used = (map.get("ref").is_some_and(|r| r == "TARGET"))
                .then(|| map.get("slot").and_then(Value::as_u64).unwrap_or(0));
            used.is_none_or(|slot| slot < slots as u64) && map.values().all(|v| aimed(v, slots))
        }
        _ => true,
    }
}

/// Puts `body` in the place of the blank instruction.
pub(super) fn splice(effect: &mut Vec<Value>, body: &[Value]) -> Option<()> {
    let blank = rest();
    if let Some(at) = effect.iter().position(|v| *v == blank) {
        effect.splice(at..=at, body.iter().cloned());
        return Some(());
    }
    fn walk(value: &mut Value, body: &[Value]) -> Option<()> {
        match value {
            Value::Array(items) => {
                splice(items, body).or_else(|| items.iter_mut().find_map(|v| walk(v, body)))
            }
            Value::Object(map) => map.values_mut().find_map(|v| walk(v, body)),
            _ => None,
        }
    }
    effect.iter_mut().find_map(|v| walk(v, body))
}

/// Gives the targets of a reading their place behind the first `by` slots of the ability.
pub(super) fn hold(reading: &mut Reading, by: usize) {
    for target in &mut reading.targets {
        if let Some(slot) = target["slot"].as_u64() {
            target["slot"] = json!(slot + by as u64);
        }
        shift(&mut target["selector"], by as u64, HELD);
    }
    for step in &mut reading.effect {
        shift(step, by as u64, HELD);
    }
}

/// Moves the targets of a part behind those of its step.
pub(super) fn shift(value: &mut Value, by: u64, name: &str) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| shift(v, by, name)),
        Value::Object(map) => {
            // A delayed or reflexive trigger has its own targets when it lists them.
            if map.contains_key("targets") {
                return;
            }
            if map.get("ref").is_some_and(|r| r == "TARGET")
                && let Some(slot) = map.get("slot").and_then(Value::as_u64)
            {
                map.insert("slot".into(), json!(slot + by));
                map.insert("ref".into(), json!(name));
            }
            map.values_mut().for_each(|v| shift(v, by, name));
        }
        _ => {}
    }
}

/// The references of a whole ability, as the engine names them.
pub(super) fn release(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(release),
        Value::Object(map) => {
            if map.get("ref").is_some_and(|r| r == HELD) {
                map.insert("ref".into(), json!("TARGET"));
            }
            map.values_mut().for_each(release);
        }
        _ => {}
    }
}

/// Puts the conditions of a description in the place of its blank noun.
pub(super) fn describe(value: &mut Value, noun: &str, part: &[Value]) -> usize {
    let blank = kind(noun);
    fn walk(value: &mut Value, blank: &Value, part: &[Value]) -> usize {
        match value {
            Value::Array(items) => items.iter_mut().map(|v| walk(v, blank, part)).sum(),
            Value::Object(map) => {
                if map.get("pred") == Some(&blank["pred"])
                    && map.get("value") == Some(&blank["value"])
                {
                    map.remove("pred");
                    map.remove("value");
                    if let Value::Object(all) = super::phrase::all(part.to_vec()) {
                        map.extend(all);
                    }
                    return 1;
                }
                if map.get("op").is_some_and(|op| op == "AND")
                    && let Some(Value::Array(items)) = map.get_mut("conditions")
                    && let Some(at) = items.iter().position(|v| v == blank)
                {
                    items.splice(at..=at, part.iter().cloned());
                    return 1 + map
                        .values_mut()
                        .map(|v| walk(v, blank, part))
                        .sum::<usize>();
                }
                map.values_mut().map(|v| walk(v, blank, part)).sum()
            }
            _ => 0,
        }
    }
    walk(value, &blank, part)
}

/// Puts an amount in the place of its blank number.
pub(super) fn count_as(value: &mut Value, number: i64, amount: &Value) -> usize {
    let minus = json!({"MATH":{"op":"MUL","lhs":{"LITERAL":-1},"rhs":amount}});
    let (plus, less) = (json!(number), json!(-number));
    match value {
        Value::Array(items) => items.iter_mut().map(|v| count_as(v, number, amount)).sum(),
        Value::Object(map) => {
            if map.len() == 1
                && let Some(literal) = map.get("LITERAL")
            {
                if *literal == plus {
                    *value = amount.clone();
                    return 1;
                }
                if *literal == less {
                    *value = minus;
                    return 1;
                }
                return 0;
            }
            let mut uses = 0;
            for (key, v) in map.iter_mut() {
                if matches!(key.as_str(), "power" | "toughness") && *v == plus {
                    *v = amount.clone();
                    uses += 1;
                } else if matches!(key.as_str(), "power" | "toughness") && *v == less {
                    *v = minus.clone();
                    uses += 1;
                } else {
                    uses += count_as(v, number, amount);
                }
            }
            uses
        }
        _ => 0,
    }
}

/// Puts what earlier steps left in the place of the blank targets that stand for it.
pub(super) fn point(reading: &mut Reading, found: &[(Found, &str)]) -> Option<()> {
    for (one, noun) in found {
        let mut at = reading.targets.iter().enumerate().filter(|(_, target)| {
            if one.player {
                target["selector"] == json!({"pred":"IS_PLAYER"})
            } else {
                count(&target["selector"], &kind(noun)) == 1
            }
        });
        let (index, _) = at.next()?;
        if at.next().is_some() {
            return None;
        }
        let target = reading.targets.remove(index);
        let slot = index as u64;
        // What else the sentence says about them picks some of a group.
        let extras = if one.player {
            Vec::new()
        } else {
            extras(&target["selector"], &kind(noun))?
        };
        let one = &if extras.is_empty() {
            one.clone()
        } else {
            (one.many && !one.reference.is_null()).then_some(())?;
            let mut list = extras;
            let mut same = one.reference.clone();
            same["pred"] = json!("SAME_AS");
            list.insert(0, same);
            Found {
                reference: super::phrase::filter(one.zone?, list),
                before: None,
                ..one.clone()
            }
        };
        let mut uses = 0;
        for step in &mut reading.effect {
            put(step, slot, one, &mut uses)?;
        }
        for (n, target) in reading.targets.iter_mut().enumerate() {
            put(&mut target["selector"], slot, one, &mut uses)?;
            target["slot"] = json!(n);
        }
        (uses > 0).then_some(())?;
    }
    Some(())
}

/// The conditions of a blank target other than its noun.
fn extras(selector: &Value, noun: &Value) -> Option<Vec<Value>> {
    let own = json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
    let mut inner = selector.clone();
    let yard = inner.as_object_mut()?.remove("zones") == Some(json!(["GRAVEYARD"]));
    if inner == *noun {
        return Some(Vec::new());
    }
    let list = (inner["op"] == "AND").then(|| inner["conditions"].as_array())??;
    Some(
        list.iter()
            .filter(|c| *c != noun && !(yard && **c == own))
            .cloned()
            .collect(),
    )
}

/// Replaces one target reference, and closes the gap in the numbers of the others.
fn put(value: &mut Value, slot: u64, found: &Found, uses: &mut usize) -> Option<()> {
    match value {
        Value::Array(items) => items.iter_mut().try_for_each(|v| put(v, slot, found, uses)),
        Value::Object(map) => {
            if map.contains_key("targets") {
                return None;
            }
            if map.get("ref").is_some_and(|r| r == "TARGET") {
                let here = map.get("slot").and_then(Value::as_u64)?;
                if here == slot {
                    *uses += 1;
                    // A group of players can stand only where a player stands alone.
                    if (found.reference.get("players").is_some()
                        || found.reference.get("zones").is_some())
                        && map.len() != 2
                    {
                        return None;
                    }
                    map.remove("slot");
                    if found.reference.get("ref").is_none() {
                        map.remove("ref");
                    }
                    // CR 608.2h. What an object was before it left is read from what it was.
                    let read = map.contains_key("attr");
                    let reference = found.before.as_ref().filter(|_| read);
                    for (key, v) in reference.unwrap_or(&found.reference).as_object()? {
                        map.insert(key.clone(), v.clone());
                    }
                    if map.get("pred").is_some_and(|p| p == "SAME_AS") && map.contains_key("zones")
                    {
                        place(map, found)?;
                    }
                } else if here > slot {
                    map.insert("slot".into(), json!(here - 1));
                }
            }
            // The zone of the blank isn't the zone of what it stands for.
            if map.contains_key("zones")
                && map.get("conditions").is_some_and(|c| {
                    c.as_array().is_some_and(|c| {
                        c.iter().any(|c| {
                            c["pred"] == "SAME_AS" && c["ref"] == "TARGET" && c["slot"] == slot
                        })
                    })
                })
            {
                place(map, found)?;
            }
            map.values_mut().try_for_each(|v| put(v, slot, found, uses))
        }
        _ => Some(()),
    }
}

fn place(map: &mut serde_json::Map<String, Value>, found: &Found) -> Option<()> {
    map.insert("zones".into(), json!([found.zone?]));
    Some(())
}

/// Has a trigger that waits keep what the steps before it name.
pub(super) fn capture(value: &mut Value) -> Option<()> {
    match value {
        Value::Array(items) => items.iter_mut().try_for_each(capture),
        Value::Object(map) => {
            if map
                .get("op")
                .is_some_and(|op| op == "CREATE_DELAYED_TRIGGER")
            {
                let mut held = Vec::new();
                hold_refs(map.get_mut("effect")?, "", &mut held)?;
                if !held.is_empty() {
                    let captures = map
                        .entry("captures")
                        .or_insert_with(|| json!({}))
                        .as_object_mut()?;
                    for (n, reference) in held.into_iter().enumerate() {
                        captures.insert(format!("$held{n}"), reference);
                    }
                }
                return Some(());
            }
            map.values_mut().try_for_each(capture)
        }
        _ => Some(()),
    }
}

fn hold_refs(value: &mut Value, key: &str, held: &mut Vec<Value>) -> Option<()> {
    match value {
        Value::Array(items) => items.iter_mut().try_for_each(|v| hold_refs(v, key, held)),
        Value::Object(map) => {
            // The number belongs to a scope that is over by then.
            if map.contains_key("MEMORY") && map.contains_key("in") {
                return None;
            }
            let name = |k: &str| map.get(k).and_then(Value::as_str).unwrap_or("");
            let outer = name("ref") == HELD
                || ["$step", "$before", "$each"]
                    .iter()
                    .any(|start| name("var").starts_with(start))
                || name("key").starts_with("step.");
            if outer {
                // Only objects can be kept.
                if matches!(
                    key,
                    "player" | "payer" | "chooser" | "who" | "underControlOf" | "controller"
                ) || name("var").starts_with("$before")
                {
                    return None;
                }
                let mut reference = serde_json::Map::new();
                for k in ["ref", "slot", "var", "key"] {
                    if let Some(v) = map.remove(k) {
                        reference.insert(k.into(), v);
                    }
                }
                let reference = Value::Object(reference);
                let n = held
                    .iter()
                    .position(|v| *v == reference)
                    .unwrap_or_else(|| {
                        held.push(reference);
                        held.len() - 1
                    });
                map.insert("ref".into(), json!("BOUND"));
                map.insert("var".into(), json!(format!("$held{n}")));
            }
            map.iter_mut().try_for_each(|(k, v)| hold_refs(v, k, held))
        }
        _ => Some(()),
    }
}
