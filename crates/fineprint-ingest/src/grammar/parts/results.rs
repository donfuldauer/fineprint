// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a step leaves for the steps after it, and the words that name it.

use super::blank::{self, HELD};
use super::{Reading, Scope};
use serde_json::{Value, json};

/// An object, a group of objects or a player that an earlier step names.
#[derive(Clone, Debug)]
pub(super) struct Found {
    /// How the instructions refer to it now.
    pub(super) reference: Value,
    /// How they refer to what it was before it moved.
    pub(super) before: Option<Value>,
    pub(super) player: bool,
    pub(super) many: bool,
    /// The zone where it is now, where that is known.
    pub(super) zone: Option<&'static str>,
    /// The words of the step that names it.
    pub(super) words: String,
    /// How many there were, tokens and cards that nobody sees any more included.
    pub(super) count: Option<Value>,
}

/// How the last step tells later ones what it acted on.
pub(super) enum Mark {
    /// It has to say what it moved, in these variables.
    Moved { now: String, before: String },
    /// Its choice is known only inside of it.
    Chosen(String),
}

/// Objects that a step can name with "that" or "those".
const NOUNS: [&str; 12] = [
    "creature",
    "permanent",
    "card",
    "token",
    "artifact",
    "enchantment",
    "land",
    "spell",
    "luminary",
    "vehicle",
    "equipment",
    "aura",
];

/// What can stand between "the" and the noun.
const DEEDS: [&str; 10] = [
    "chosen",
    "destroyed",
    "discarded",
    "exiled",
    "milled",
    "returned",
    "revealed",
    "sacrificed",
    "tapped",
    "untapped",
];

/// The place of `word` in `text` as a whole word.
fn find(text: &str, word: &str) -> Option<usize> {
    let edge = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '-');
    text.match_indices(word).map(|(at, _)| at).find(|&at| {
        edge(text[..at].chars().next_back()) && edge(text[at + word.len()..].chars().next())
    })
}

/// The first words of `text` that name an earlier object or player: their place, their length,
/// whether they are plural, whose they are, and their noun.
struct Mention {
    at: usize,
    len: usize,
    many: bool,
    /// "Its": the blank gets the ending of a possessive.
    owns: bool,
    noun: Option<&'static str>,
}

fn object(text: &str) -> Option<Mention> {
    let mut out: Vec<Mention> = Vec::new();
    let mut add = |word: &str, many, owns, noun| {
        if let Some(at) = find(text, word) {
            out.push(Mention {
                at,
                len: word.len(),
                many,
                owns,
                noun,
            });
        }
    };
    add("it", false, false, None);
    add("its", false, true, None);
    add("them", true, false, None);
    add("each of them", true, false, None);
    add("they", true, false, None);
    for noun in NOUNS {
        add(&format!("that {noun}"), false, false, Some(noun));
        add(&format!("those {noun}s"), true, false, Some(noun));
        add(&format!("each of those {noun}s"), true, false, Some(noun));
        for deed in DEEDS {
            add(&format!("the {deed} {noun}"), false, false, Some(noun));
            add(&format!("the {deed} {noun}s"), true, false, Some(noun));
            add(
                &format!("the {noun} {deed} this way"),
                false,
                false,
                Some(noun),
            );
            add(
                &format!("the {noun}s {deed} this way"),
                true,
                false,
                Some(noun),
            );
        }
        add(&format!("the {noun}"), false, false, Some(noun));
    }
    for rest in REST {
        add(rest, true, false, Some("rest"));
    }
    out.into_iter().min_by_key(|m| (m.at, usize::MAX - m.len))
}

/// Words for the cards of a group that nothing has happened to yet.
const REST: [&str; 8] = [
    "the rest",
    "the other cards",
    "the other card",
    "the other",
    "all other cards revealed this way",
    "all other cards exiled this way",
    "all the other cards revealed this way",
    "the remaining cards",
];

fn player(text: &str) -> Option<Mention> {
    ["that player", "that opponent", "the player"]
        .iter()
        .filter_map(|word| {
            Some(Mention {
                at: find(text, word)?,
                len: word.len(),
                many: false,
                owns: false,
                noun: None,
            })
        })
        .min_by_key(|m| m.at)
}

/// The newest thing that a mention can mean. Two of the same step leave it open.
fn candidate<'a>(mention: &Mention, found: &'a [Found], player: bool) -> Option<&'a Found> {
    let fits = |f: &&Found| {
        f.player == player
            && f.many == mention.many
            && (mention.noun == Some("rest")) == (f.words == "the rest")
            && mention.noun.is_none_or(|noun| match noun {
                "rest" => true,
                "card" => f.zone != Some("BATTLEFIELD"),
                "permanent" => f.zone == Some("BATTLEFIELD"),
                _ => {
                    find(&f.words, noun).is_some() || find(&f.words, &format!("{noun}s")).is_some()
                }
            })
    };
    let last = found.iter().rev().find(fits)?;
    let same = found
        .iter()
        .filter(fits)
        .filter(|f| f.words == last.words && f.reference != last.reference)
        .count();
    (same == 0).then_some(last)
}

/// What a whole phrase names.
pub(super) fn exact(phrase: &str, found: &[Found]) -> Option<Found> {
    let mention = object(phrase)?;
    (mention.at == 0 && mention.len == phrase.len() && !mention.owns).then_some(())?;
    candidate(&mention, found, false).cloned()
}

/// The player that a whole phrase names.
pub(super) fn exact_player(phrase: &str, found: &[Found]) -> Option<Found> {
    let mention = player(phrase)?;
    (mention.at == 0 && mention.len == phrase.len()).then_some(())?;
    candidate(&mention, found, true).cloned()
}

/// The things of the last step that "[kind] [verb] this way" names, with their kind.
pub(super) fn this_way<'t>(text: &'t str, found: &[Found]) -> Option<(Found, &'t str)> {
    let (kind, deed) = text.strip_suffix(" this way")?.rsplit_once(' ')?;
    let kind = ["that was", "that were", "that"]
        .iter()
        .find_map(|w| kind.strip_suffix(w))
        .unwrap_or(kind)
        .trim_end();
    let last = found.last().filter(|f| !f.player)?;
    let stem = match deed {
        "put" => "put",
        "lost" => return None,
        "created" => "create",
        "sacrificed" => "sacrifice",
        _ => deed.strip_suffix("ed")?,
    };
    last.words.contains(stem).then(|| (last.clone(), kind))
}

/// `text` with blank targets in place of what it says about earlier steps.
pub(super) fn resolve(text: &str, found: &[Found]) -> Vec<(String, Vec<(Found, &'static str)>)> {
    let mut out = Vec::new();
    let blank = |text: &str, mention: &Mention, one: &Found, noun: &str| {
        let on_battlefield = matches!(one.zone, Some("BATTLEFIELD") | None);
        let phrase = match (one.player, one.many, on_battlefield) {
            (true, _, _) => "target player".to_owned(),
            (_, false, true) => format!("target {noun}"),
            (_, true, true) => format!("any number of target {noun}s"),
            (_, false, false) => format!("target {noun} card from your graveyard"),
            (_, true, false) => format!("any number of target {noun} cards from your graveyard"),
        };
        let owns = if mention.owns { "'s" } else { "" };
        format!(
            "{}{phrase}{owns}{}",
            &text[..mention.at],
            &text[mention.at + mention.len..]
        )
    };
    let Some(noun) = blank::noun(text) else {
        return out;
    };
    let who = player(text).and_then(|m| Some((candidate(&m, found, true)?.clone(), m)));
    let what = object(text).and_then(|m| Some((candidate(&m, found, false)?.clone(), m)));
    if let Some((one, mention)) = &what {
        let first = blank(text, mention, one, noun);
        // The same thing again in the same sentence.
        if let Some(more) = object(&first)
            && let Some(other) = candidate(&more, found, false)
            && other.reference == one.reference
            && !more.owns
            && !one.many
        {
            let zone = if matches!(one.zone, Some("BATTLEFIELD") | None) {
                "it"
            } else {
                "that card"
            };
            out.push((
                format!(
                    "{}{zone}{}",
                    &first[..more.at],
                    &first[more.at + more.len..]
                ),
                vec![(one.clone(), noun)],
            ));
        } else {
            out.push((first, vec![(one.clone(), noun)]));
        }
    }
    if let Some((one, mention)) = &who {
        let first = blank(text, mention, one, noun);
        out.push((first.clone(), vec![(one.clone(), noun)]));
        if let Some(mention) = object(&first)
            && let Some(other) = candidate(&mention, found, false)
        {
            out.push((
                blank(&first, &mention, other, noun),
                vec![(one.clone(), noun), (other.clone(), noun)],
            ));
        }
    }
    out
}

/// The targets of a reading that a later step can name. `name` says whether their numbers are
/// those of the step or of the ability.
pub(super) fn targets_of(reading: &Reading, words: &str, scope: &mut Scope, name: &str) {
    for target in &reading.targets {
        let selector = &target["selector"];
        let text = selector.to_string();
        let player = text.contains("IS_PLAYER");
        if player && text.contains("IS_CREATURE") {
            continue;
        }
        scope.found.push(Found {
            reference: json!({"ref":name,"slot":target["slot"]}),
            before: None,
            player,
            many: target["max"] != 1,
            zone: match selector["zones"].as_array().map(Vec::as_slice) {
                Some([zone]) => zone_name(zone),
                _ => None,
            },
            words: words.to_owned(),
            count: None,
        });
        // "That player" after "target creature an opponent controls".
        if !player && target["max"] == 1 && text.contains("CONTROLLED_BY") {
            let of = json!({"ref":name,"slot":target["slot"]});
            scope.found.push(Found {
                reference: json!({"ref":"CONTROLLER_OF","of":of}),
                before: None,
                player: true,
                many: false,
                zone: None,
                words: words.to_owned(),
                count: None,
            });
        }
    }
}

fn zone_name(zone: &Value) -> Option<&'static str> {
    [
        "BATTLEFIELD",
        "GRAVEYARD",
        "EXILE",
        "HAND",
        "LIBRARY",
        "STACK",
    ]
    .into_iter()
    .find(|z| zone == z)
}

/// Notes what a step leaves for later ones.
pub(super) fn record(reading: &mut Reading, words: &str, scope: &mut Scope) -> Option<Mark> {
    targets_of(reading, words, scope, HELD);
    let n = scope.names;
    let last = reading.effect.last_mut()?;
    let op = last["op"].as_str()?.to_owned();
    // Numbers that belong to an older step no longer count.
    let forget = |scope: &mut Scope| scope.found.iter_mut().for_each(|f| f.count = None);
    if matches!(op.as_str(), "CREATE_TOKEN" | "CREATE_COPY_TOKEN") {
        let extras = if op == "CREATE_TOKEN" {
            "modifiers"
        } else {
            "except"
        };
        let key = match last[extras]["rememberAs"].as_str() {
            Some(key) => key.to_owned(),
            None => {
                let key = format!("step.token.{n}");
                if last[extras].is_null() {
                    last[extras] = json!({});
                }
                last[extras]["rememberAs"] = json!(key);
                key
            }
        };
        scope.names += 1;
        let reference = json!({"ref":"REMEMBERED","key":key});
        scope.found.push(Found {
            count: Some(json!({"COUNT":reference})),
            reference,
            before: None,
            player: false,
            many: !(last["count"].is_null() || last["count"] == json!({"LITERAL":1})),
            zone: Some("BATTLEFIELD"),
            words: words.to_owned(),
        });
        return None;
    }
    // Cards of a library that later steps sort.
    if matches!(op.as_str(), "REVEAL" | "LOOK_AT")
        && last["objects"]["zones"] == json!(["LIBRARY"])
        && !last["objects"]["count"].is_null()
    {
        let key = format!("step.cards.{n}");
        let top = last["objects"].clone();
        let reference = json!({"ref":"REMEMBERED","key":key});
        last["objects"] =
            json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key});
        let at = reading.effect.len() - 1;
        reading.effect.insert(
            at,
            json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":top}),
        );
        scope.names += 1;
        for words in ["the rest", words] {
            scope.found.push(Found {
                reference: if words == "the rest" {
                    json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key})
                } else {
                    reference.clone()
                },
                before: None,
                player: false,
                many: words == "the rest" || top["count"] != json!({"LITERAL":1}),
                zone: Some("LIBRARY"),
                words: words.to_owned(),
                count: None,
            });
        }
        return None;
    }
    // A choice around the action.
    let mut act = &*last;
    let mut chosen = None;
    if op == "CHOOSE_FROM"
        && let Some([only]) = last["body"].as_array().map(Vec::as_slice)
        && last["eachChooser"].is_null()
    {
        if last["choice"]["kind"] == "OBJECTS" {
            chosen = Some(last["choice"]["max"] != json!({"LITERAL":1}));
        }
        act = only;
    }
    let verb = act["op"].as_str()?.to_owned();
    let zone = match verb.as_str() {
        "DESTROY" | "SACRIFICE" | "DISCARD" | "MILL" => Some("GRAVEYARD"),
        "MOVE" => zone_name(&act["toZone"]),
        _ => None,
    };
    let Some(zone) = zone else {
        // What the step chose, for the steps that go inside of it.
        let many = chosen?;
        let origin = match last["choice"]["candidates"]["SELECTOR"]["zones"]
            .as_array()
            .map(Vec::as_slice)
        {
            Some([zone]) => zone_name(zone),
            _ => None,
        };
        let name = format!("$step{n}");
        let bind = last["bind"].clone();
        rename(last, &bind, &json!(name));
        scope.names += 1;
        scope.found.push(Found {
            reference: json!({"ref":"BOUND","var":name}),
            before: None,
            player: false,
            many,
            zone: origin,
            words: words.to_owned(),
            count: None,
        });
        return Some(Mark::Chosen(name));
    };
    let objects = &act["objects"];
    let held = objects["ref"] == HELD;
    let many = if let Some(many) = chosen {
        many
    } else if held {
        let old = scope
            .found
            .iter_mut()
            .rev()
            .find(|f| f.reference == *objects)?;
        old.many
    } else if let Some(choice) = act.get("choice").filter(|c| c.is_object()) {
        choice["max"] != json!({"LITERAL":1})
    } else if verb == "MOVE" || verb == "DESTROY" {
        !matches!(
            objects["ref"].as_str(),
            Some("SELF" | "ENCHANTED" | "EQUIPPED")
        ) && !(objects["ref"] == "BOUND" && objects["var"] == "$triggerSubject")
            && objects["count"] != json!({"LITERAL":1})
            && !scope
                .found
                .iter()
                .any(|f| f.reference == *objects && !f.many)
    } else {
        act["count"] != json!({"LITERAL":1})
    };
    let (now, before) = (format!("$step{n}"), format!("$before{n}"));
    scope.names += 1;
    let origin = if chosen.is_some() {
        &last["choice"]["candidates"]["SELECTOR"]["zones"]
    } else {
        &objects["zones"]
    };
    let old = if held {
        Some(objects.clone())
    } else if matches!(verb.as_str(), "DESTROY" | "SACRIFICE") || *origin == json!(["BATTLEFIELD"])
    {
        Some(json!({"ref":"BOUND","var":before}))
    } else {
        None
    };
    // What moved is no longer where it was.
    let objects = objects.clone();
    scope.found.retain(|f| f.reference != objects);
    forget(scope);
    scope.found.push(Found {
        // Nobody follows a card into a hidden zone.
        reference: if matches!(zone, "HAND" | "LIBRARY") {
            Value::Null
        } else {
            json!({"ref":"BOUND","var":now})
        },
        before: old,
        player: false,
        many,
        zone: Some(zone),
        words: words.to_owned(),
        count: Some(json!({"MEMORY":"resolution.movedCount","in":now})),
    });
    Some(Mark::Moved { now, before })
}

/// Drops the objects that a step moved somewhere inside of it: they are no longer what later steps
/// would find under the same name.
pub(super) fn forget(effect: &[Value], scope: &mut Scope) {
    fn moved(value: &Value, out: &mut Vec<Value>) {
        match value {
            Value::Array(items) => items.iter().for_each(|v| moved(v, out)),
            Value::Object(map) => {
                if map.get("op").is_some_and(|op| {
                    [
                        "MOVE",
                        "DESTROY",
                        "SACRIFICE",
                        "DISCARD",
                        "PUT_ON_TOP_OR_BOTTOM",
                    ]
                    .iter()
                    .any(|o| op == o)
                }) {
                    out.extend(map.get("objects").cloned());
                }
                map.values().for_each(|v| moved(v, out));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    effect.iter().for_each(|v| moved(v, &mut out));
    if !out.is_empty() {
        scope.names += 1;
        // "That many" no longer counts what an older step moved.
        let last = effect
            .last()
            .is_some_and(|v| v["op"] == "PUT_ON_TOP_OR_BOTTOM");
        if last {
            scope.found.iter_mut().for_each(|f| f.count = None);
        }
        scope
            .found
            .retain(|f| f.reference.is_null() || !out.contains(&f.reference));
    }
}

/// Gives a variable another name.
fn rename(value: &mut Value, from: &Value, to: &Value) {
    if value == from {
        *value = to.clone();
        return;
    }
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| rename(v, from, to)),
        Value::Object(map) => map.values_mut().for_each(|v| rename(v, from, to)),
        _ => {}
    }
}

/// Takes the note off that says which step a number belongs to.
fn plain(value: &mut Value, name: &str) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| plain(v, name)),
        Value::Object(map) => {
            if map.contains_key("MEMORY") && map.get("in").is_some_and(|n| n == name) {
                map.remove("in");
            }
            map.values_mut().for_each(|v| plain(v, name));
        }
        _ => {}
    }
}

/// Whether a step of several players is followed by one that gives each of them the number of all
/// the cards together. "That many" is a number of its own for each player.
pub(super) fn shared_count(first: &[Value], more: &[Value]) -> bool {
    fn group(map: &serde_json::Map<String, Value>) -> bool {
        map.get("player")
            .is_some_and(|p| p.get("players").is_some() || p["ref"] == "EACH_OPPONENT")
    }
    fn any(value: &Value, test: &dyn Fn(&serde_json::Map<String, Value>) -> bool) -> bool {
        match value {
            Value::Array(items) => items.iter().any(|v| any(v, test)),
            Value::Object(map) => test(map) || map.values().any(|v| any(v, test)),
            _ => false,
        }
    }
    first
        .iter()
        .any(|v| any(v, &|map| map.contains_key("op") && group(map)))
        && more.iter().any(|v| {
            any(v, &|map| {
                map.contains_key("op")
                    && group(map)
                    && ["count", "amount"].iter().any(|field| {
                        map.get(*field)
                            .is_some_and(|n| n.to_string().contains("resolution.movedCount"))
                    })
            })
        })
}

/// Adds the later instructions. The movement that they name has to come first in the scope of its
/// variables.
pub(super) fn attach(effect: &mut Vec<Value>, mut more: Vec<Value>, mark: &Option<Mark>) {
    let uses = |name: &str| {
        let name = format!("\"{name}\"");
        more.iter().any(|v| v.to_string().contains(&name))
    };
    match mark {
        Some(Mark::Moved { now, before }) if uses(now) || uses(before) => {
            let previous = uses(before);
            if let Some(last) = effect.pop() {
                more.iter_mut().for_each(|v| plain(v, now));
                let mut step = json!({"op":"FOLLOW_MOVE","bind":now});
                if previous {
                    step["previousBind"] = json!(before);
                }
                let mut body = vec![last];
                body.append(&mut more);
                step["body"] = Value::Array(body);
                effect.push(step);
            }
        }
        Some(Mark::Chosen(name)) if uses(name) => {
            if let Some(body) = effect.last_mut().and_then(|v| v["body"].as_array_mut()) {
                body.append(&mut more);
            }
        }
        _ => effect.append(&mut more),
    }
}
