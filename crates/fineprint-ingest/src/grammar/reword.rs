// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A second reading of a line that the grammar leaves as residue (REQ-ING-005, REQ-ING-008).
//!
//! Printed text says some things in more than one way. This module replaces a phrase by another one
//! with exactly the same meaning and hands the line back to the grammar. Each replacement states
//! when the two phrases mean the same, and a check of the compiled ability confirms it. When a
//! condition isn't met the line stays residue.

use fineprint_dsl::ability::AbilityAST;
use serde_json::{Value, json};

/// Nouns that name one object which an instruction acts on.
const NOUNS: [&str; 6] = [
    "creature",
    "artifact",
    "enchantment",
    "permanent",
    "land",
    "wall",
];

/// What the compiled ability has to look like for the replacement to hold.
#[derive(Default)]
struct Checks {
    /// CR 701.19c. The objects that a DESTROY names and that can't be regenerated.
    no_regeneration: Option<String>,
    /// The damaged creature that the line now exiles is one that can't be regenerated.
    unregenerated: Option<Rider>,
    /// "Its" now stands for the only target.
    its_target: bool,
    /// "Its controller" now stands for the controller of the only target.
    its_player: bool,
}

/// Which objects a rider of damage names, and whether it also exiles them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rider {
    /// "A creature dealt damage this way can't be regenerated this turn."
    Damaged,
    /// "If it's a creature, it can't be regenerated this turn, and if it would die this turn, exile
    /// it instead."
    Target,
}

/// The reading of `text` with other words, if there is one. `compile` reads a line once.
pub(super) fn second_reading(
    text: &str,
    compile: impl Fn(&str) -> Option<AbilityAST>,
) -> Option<AbilityAST> {
    // Text in quotes belongs to another ability.
    if text.contains('"') {
        return None;
    }
    let mut checks = Checks::default();
    let mut line = text.to_owned();
    line = destroy_rider(&line, &mut checks).unwrap_or(line);
    line = named_target(&line, &mut checks).unwrap_or(line);
    line = chosen_last(&line);
    line = others(&line);
    line = unenchanted(&line);
    line = either_card(&line);
    line = super::group_forms::plain_conditions(&line);
    line = super::group_forms::reorder(&line);
    line = damage_rider(&line, &mut checks).unwrap_or(line);
    line = super::joined_forms::same_words(&line);
    line = super::joined_forms::event_pronouns(&line).unwrap_or(line);
    if line == text {
        return None;
    }
    let mut ability = serde_json::to_value(compile(&line)?).ok()?;
    if let Some(noun) = &checks.no_regeneration {
        (forbid_regeneration(&mut ability, noun) > 0).then_some(())?;
    }
    if let Some(rider) = checks.unregenerated {
        (swap_rider(&mut ability, rider)? == 1).then_some(())?;
    }
    if checks.its_target {
        attributes_to_target(&mut ability);
    }
    if (checks.its_target && !all_of_target(&ability, &["ATTR"]))
        || (checks.its_player && !all_of_target(&ability, &["CONTROLLER_OF", "OWNER_OF"]))
    {
        return None;
    }
    serde_json::from_value(ability).ok()
}

/// "[Those objects] can't be regenerated" after the only instructions that destroy. The rider
/// says how they destroy, so it can be read with the instructions themselves.
fn destroy_rider(text: &str, checks: &mut Checks) -> Option<String> {
    const END: &str = " can't be regenerated";
    let end = text.find(END)?;
    let tail = &text[end + END.len()..];
    if tail.contains(END) || !(tail.is_empty() || tail.starts_with('.')) {
        return None;
    }
    let head = &text[..end];
    let start = [". ", " and ", ".\n"]
        .iter()
        .filter_map(|cut| head.rfind(cut).map(|at| (at, cut.len())))
        .max()?;
    let (before, subject) = (&head[..start.0], &head[start.0 + start.1..]);
    let noun = match subject {
        "it" | "they" => "",
        _ => {
            let named = subject
                .strip_suffix(" destroyed this way")
                .map(|s| s.strip_prefix("a ").or(s.strip_prefix("an ")).unwrap_or(s))
                .or_else(|| subject.strip_prefix("that "))
                .or_else(|| subject.strip_prefix("those "))
                .or_else(|| subject.strip_prefix("the "))?;
            NOUNS.into_iter().find(|noun| {
                named
                    .strip_prefix(noun)
                    .is_some_and(|s| matches!(s, "" | "s"))
            })?
        }
    };
    if !before.contains("destroy") || tail.contains("destroy") {
        return None;
    }
    // "It" and "they" name what the sentence just before destroys.
    if noun.is_empty() || !subject.ends_with(" destroyed this way") {
        let last = before.rfind(". ").map_or(before, |at| &before[at + 2..]);
        let (_, phrase) = last.split_once("destroy ")?;
        if before.matches("destroy").count() != 1 {
            return None;
        }
        // "Target artifact" isn't "that creature".
        let named = |noun: &str| {
            let is = |word: &str| word.strip_suffix('s').unwrap_or(word) == noun;
            phrase.split(' ').any(is)
        };
        if !matches!(noun, "" | "permanent") && !named(noun) && NOUNS.into_iter().any(named) {
            return None;
        }
    }
    checks.no_regeneration = Some(noun.to_owned());
    Some(format!("{before}{tail}"))
}

/// Marks every DESTROY whose objects can be a `noun`, and counts them.
fn forbid_regeneration(v: &mut Value, noun: &str) -> usize {
    match v {
        Value::Array(items) => items.iter_mut().map(|v| forbid_regeneration(v, noun)).sum(),
        Value::Object(map) => {
            if map.get("op").is_some_and(|op| op == "DESTROY") {
                let objects = &map["objects"];
                let kind = if objects["pred"] == "HAS_CARD_TYPE" {
                    objects["value"]["name"].as_str()
                } else {
                    objects["pred"].as_str().and_then(|p| p.strip_prefix("IS_"))
                };
                // Lands that are destroyed aren't "creatures destroyed this way".
                if kind.is_some_and(|kind| {
                    !matches!(noun, "" | "permanent" | "wall")
                        && !kind.eq_ignore_ascii_case(noun)
                        && NOUNS.contains(&kind.to_ascii_lowercase().as_str())
                }) {
                    return 0;
                }
                map.insert("noRegeneration".into(), json!(true));
                return 1;
            }
            map.values_mut().map(|v| forbid_regeneration(v, noun)).sum()
        }
        _ => 0,
    }
}

/// "Creatures of the chosen type you control" for "creatures you control of the chosen type".
fn chosen_last(text: &str) -> String {
    const TYPE: &str = " of the chosen type";
    let mut line = text.to_owned();
    for whose in [
        " you control",
        " your opponents control",
        " an opponent controls",
        " that player controls",
    ] {
        line = line.replace(&format!("{TYPE}{whose}"), &format!("{whose}{TYPE}"));
    }
    line
}

/// "Unenchanted creatures" for "creatures that aren't enchanted".
fn unenchanted(text: &str) -> String {
    let mut line = text.to_owned();
    for noun in NOUNS {
        line = line
            .replace(
                &format!("{noun}s that aren't enchanted"),
                &format!("unenchanted {noun}s"),
            )
            .replace(
                &format!("{noun} that isn't enchanted"),
                &format!("unenchanted {noun}"),
            );
    }
    line
}

/// "Instant or sorcery cards" for several target "instant and/or sorcery cards".
fn either_card(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(" target ") {
        let (before, tail) = rest.split_at(at + " target ".len());
        line.push_str(before);
        let end = tail.find(" cards").unwrap_or(0);
        let (group, tail) = tail.split_at(end);
        if group.contains(['.', '~']) {
            line.push_str(group);
        } else {
            line.push_str(&group.replace(" and/or ", " or "));
        }
        rest = tail;
    }
    line.push_str(rest);
    line
}

/// CR 701.19c. A rider of damage about regeneration has the form of the one that exiles.
fn damage_rider(text: &str, checks: &mut Checks) -> Option<String> {
    const EXILES: &str =
        ". if a creature dealt damage this way would die this turn, exile it instead";
    if text.contains(EXILES) {
        return None;
    }
    let riders = [
        (
            ". creatures dealt damage this way can't be regenerated this turn",
            Rider::Damaged,
        ),
        (
            ". a creature dealt damage this way can't be regenerated this turn",
            Rider::Damaged,
        ),
        (
            ". if it's a creature, it can't be regenerated this turn, and if it would die this turn, exile it instead",
            Rider::Target,
        ),
    ];
    let (words, rider) = riders
        .into_iter()
        .find(|(words, _)| text.matches(words).count() == 1)?;
    checks.unregenerated = Some(rider);
    Some(text.replace(words, EXILES))
}

/// Puts the rider about regeneration in the place of the one that exiles, and counts them.
fn swap_rider(v: &mut Value, rider: Rider) -> Option<usize> {
    let mut found = 0;
    match v {
        Value::Array(items) => {
            for v in items {
                found += swap_rider(v, rider)?;
            }
        }
        Value::Object(map) => {
            if map.get("op").is_some_and(|op| op == "FOLLOW_DAMAGE") {
                let body = map.get_mut("body")?.as_array_mut()?;
                let [damage, follow] = body.as_mut_slice() else {
                    return None;
                };
                let effects = follow.get_mut("effects")?.as_array_mut()?;
                let [exile] = effects.as_mut_slice() else {
                    return None;
                };
                if exile["action"] != "EXILE_IF_CREATURE_DIES" {
                    return None;
                }
                let mut objects = exile["objects"].clone();
                if rider == Rider::Target {
                    // It is the one target, whether the damage was dealt or not.
                    objects = damage["recipients"].clone();
                    (objects["ref"] == "TARGET").then_some(())?;
                    exile["objects"] = objects.clone();
                }
                let forbid = json!({"type":"RULE","kind":"PROHIBITION","action":"REGENERATE",
                    "objects":objects});
                if rider == Rider::Target {
                    effects.push(forbid);
                } else {
                    *exile = forbid;
                }
                return Some(1);
            }
            for v in map.values_mut() {
                found += swap_rider(v, rider)?;
            }
        }
        _ => {}
    }
    Some(found)
}

/// "All other creatures" for "all creatures other than ~".
fn others(text: &str) -> String {
    let mut line = text.to_owned();
    for noun in NOUNS {
        line = line
            .replace(
                &format!("all {noun}s other than ~"),
                &format!("all other {noun}s"),
            )
            .replace(
                &format!("each {noun} other than ~"),
                &format!("each other {noun}"),
            );
    }
    line
}

/// "That creature's toughness" for "its toughness", where the line has one target, that target is
/// a creature, and nothing else is named before.
fn named_target(text: &str, checks: &mut Checks) -> Option<String> {
    if text.matches("target ").count() != 1
        || [
            " targets ",
            "~'s ",
            "its power",
            "its toughness",
            "its mana value",
        ]
        .iter()
        .any(|w| text.contains(w))
        || ["when ", "whenever ", "at "]
            .iter()
            .any(|w| text.starts_with(w))
    {
        return None;
    }
    let (_, rest) = text.split_once("target ")?;
    let phrase = &rest[..rest.find(['.', ',']).unwrap_or(rest.len())];
    let noun = NOUNS
        .into_iter()
        .rfind(|noun| phrase.split(' ').any(|word| word == *noun))?;
    // "Target land or creature" need not be "that land".
    if phrase.contains(" or ")
        && NOUNS
            .into_iter()
            .any(|other| other != noun && phrase.split(' ').any(|word| word == other))
    {
        return None;
    }
    let mut line = text.to_owned();
    for name in [format!("that {noun}'s "), format!("the {noun}'s ")] {
        for (word, attribute) in [
            ("power", true),
            ("toughness", true),
            ("mana value", true),
            ("controller", false),
            ("owner", false),
        ] {
            let printed = format!("{name}{word}");
            if line.contains(&printed) {
                line = line.replace(&printed, &format!("its {word}"));
                checks.its_target |= attribute;
                checks.its_player |= !attribute;
            }
        }
    }
    (line != text).then_some(line)
}

/// "~ deals damage equal to its power" is about the source. The printed line named the target, and
/// the line reads no attribute of anything else (see [`named_target`]).
fn attributes_to_target(v: &mut Value) {
    let target = json!({"ref":"TARGET","slot":0});
    match v {
        Value::Array(items) => items.iter_mut().for_each(attributes_to_target),
        Value::Object(map) => {
            if map.get("op").is_some_and(|op| op == "BITE") && map["source"]["ref"] == "SELF" {
                let mut power = target;
                power["attr"] = json!("POWER");
                *v = json!({"op":"DEAL_DAMAGE","source":map["source"],"recipients":map["target"],
                    "amount":{"ATTR":power}});
                return;
            }
            if let Some(a) = map.get_mut("ATTR")
                && a["ref"] == "SELF"
            {
                a["ref"] = target["ref"].clone();
                a["slot"] = target["slot"].clone();
            }
            map.values_mut().for_each(attributes_to_target);
        }
        _ => {}
    }
}

/// Whether everything that the ability reads of an object with one of `readers` is about its first
/// target.
fn all_of_target(v: &Value, readers: &[&str]) -> bool {
    let target = |r: &Value| r["ref"] == "TARGET" && r["slot"] == 0;
    match v {
        Value::Array(items) => items.iter().all(|v| all_of_target(v, readers)),
        Value::Object(map) => {
            readers.iter().all(|reader| {
                map.get(*reader).is_none_or(target)
                    && (map.get("ref").is_none_or(|r| r != reader)
                        || map.get("of").is_some_and(target))
            }) && map.values().all(|v| all_of_target(v, readers))
        }
        _ => true,
    }
}
