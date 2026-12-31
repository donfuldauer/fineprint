// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a whole line must keep that its parts can't see on their own.
//!
//! A part is read without the rest of its line, so that a word which only makes sense together with
//! another part ("that opponent", "[verb] this way", a second duration) can get a reading that the
//! line doesn't have. Such a line stays residue.

use serde_json::{Map, Value};

/// Verbs that "this way" can look back at: the word used there, and how the earlier step says it.
const DEEDS: [(&str, &[&str]); 16] = [
    ("countered", &["counter"]),
    ("created", &["create"]),
    ("destroyed", &["destroy"]),
    ("discarded", &["discard"]),
    ("drawn", &["draw"]),
    ("exiled", &["exile"]),
    ("gained", &["gain"]),
    ("lost", &["lose"]),
    ("milled", &["mill"]),
    ("removed", &["remove"]),
    ("returned", &["return"]),
    ("revealed", &["reveal"]),
    ("sacrificed", &["sacrific"]),
    ("tapped", &["tap"]),
    ("untapped", &["untap"]),
    ("dealt", &["deal", "fight"]),
];

/// Card types that aren't creatures by themselves.
const LIFELESS: [&str; 6] = [
    "Artifact",
    "Enchantment",
    "Instant",
    "Land",
    "Luminary",
    "Sorcery",
];

fn any(value: &Value, test: &dyn Fn(&Map<String, Value>) -> bool) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|v| any(v, test)),
        Value::Object(map) => test(map) || map.values().any(|v| any(v, test)),
        _ => false,
    }
}

/// Whether the reading `ability` of `text` keeps what the parts say about each other.
pub(super) fn sound(text: &str, ability: &Value) -> bool {
    antecedents(text)
        && chosen(ability)
        && targets(ability)
        && zones(text, ability)
        && counted(text, ability)
        && nouns(text, ability)
        && granted(ability)
        && (ability["kind"] != "STATIC" || steady(ability))
}

/// Words that look back need what they look back at.
fn antecedents(text: &str) -> bool {
    let earlier = |word: &str, stems: &[&str]| {
        text.match_indices(word)
            .all(|(at, _)| stems.iter().any(|stem| text[..at].contains(stem)))
    };
    let deeds = DEEDS
        .iter()
        .all(|(deed, stems)| earlier(&format!("{deed} this way"), stems));
    let opponents = earlier("that opponent", &["opponent"]);
    let exiled = earlier("remains exiled", &["exile"]);
    // The owner of the choice is the one who acts, unless the line says otherwise.
    let choice = !(text.contains(" sacrifices ") && text.contains(" of your choice"));
    // "Until your next turn" and "this turn" are two durations.
    let durations = text
        .split(". ")
        .all(|step| !step.contains(" until your next turn and ") || !step.contains(" this turn"));
    let types = !(text.contains("basic land type") && text.contains("creature type"));
    let until = !["reveal", "exile"].iter().any(|verb| {
        let other = if *verb == "reveal" { "exile" } else { "reveal" };
        text.contains(&format!("{verb} cards from the top"))
            && text.contains(&format!("until you {other} "))
    });
    deeds && opponents && exiled && choice && durations && types && until && one_kind(text)
}

/// "Target land or creature [...] that land": it needn't be one.
fn one_kind(text: &str) -> bool {
    text.match_indices("target ").all(|(at, found)| {
        let mut words = text[at + found.len()..]
            .split(|c: char| !c.is_alphanumeric())
            .take(3);
        let (Some(first), Some("or"), Some(second)) = (words.next(), words.next(), words.next())
        else {
            return true;
        };
        [first, second]
            .iter()
            .all(|noun| !text.contains(&format!("that {noun}")))
    })
}

/// A choice that the line makes is used by the line, and not only for its targets, which are chosen
/// before it.
fn chosen(ability: &Value) -> bool {
    let stored = |name: &str| any(ability, &|map| map.get("store").is_some_and(|v| v == name));
    let names = ["chosenType", "chosenColor"];
    let uses = |value: &Value, name: &str| value.to_string().contains(&format!("\"${name}\""));
    let makes = names.iter().any(|name| stored(name));
    names.iter().all(|name| {
        if stored(name) {
            let all = ability.to_string();
            all.matches(name).count() > all.matches(&format!("\"store\":\"{name}\"")).count()
                && !uses(&ability["targets"], name)
        } else {
            !makes || !uses(ability, name)
        }
    })
}

/// A target can be described by the targets before it only, and there has to be one.
fn targets(ability: &Value) -> bool {
    let Some(targets) = ability["targets"].as_array() else {
        return true;
    };
    targets.iter().all(|target| {
        let slot = target["slot"].as_u64().unwrap_or(0);
        target["max"] != 0
            && !any(&target["selector"], &|map| {
                map.get("ref").is_some_and(|r| r == "TARGET")
                    && map.get("slot").and_then(Value::as_u64).unwrap_or(0) >= slot
            })
    })
}

/// The description of what a movement takes.
fn taken<'a>(value: &'a Value, ability: &'a Value) -> Option<&'a Value> {
    // Objects that nobody follows from somewhere are described on the spot.
    if ["GRAVEYARD", "BATTLEFIELD"]
        .iter()
        .any(|zone| value["zones"] == serde_json::json!([zone]))
        && !value.to_string().contains("\"SAME_AS\"")
    {
        return Some(value);
    }
    (value["ref"] == "TARGET")
        .then(|| &ability["targets"][value["slot"].as_u64().unwrap_or(0) as usize]["selector"])
}

/// Cards go to the zones of their owners, and several cards of "a graveyard" come from the same.
fn zones(text: &str, ability: &Value) -> bool {
    let yours = |selector: &Value| {
        let own = |v: &Value| v["pred"] == "OWNED_BY" && v["player"]["ref"] == "CONTROLLER";
        own(selector)
            || selector["op"] == "AND"
                && selector["conditions"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(own))
    };
    let mine = |zone: &str| {
        ["to", "into", "on top of", "on the bottom of"]
            .iter()
            .any(|way| text.contains(&format!("{way} your {zone}")))
    };
    let astray = any(&ability["effect"], &|map| {
        let zone = match map.get("toZone").and_then(Value::as_str) {
            Some("HAND") => "hand",
            Some("LIBRARY") => "library",
            Some("GRAVEYARD") => "graveyard",
            _ => return false,
        };
        let Some(selector) = map.get("objects").and_then(|o| taken(o, ability)) else {
            return false;
        };
        mine(zone)
            && !text.contains(&format!("owner's {zone}"))
            && !text.contains(&format!("owners' {zone}"))
            && !yours(selector)
    });
    let foreign = text.contains("target player's library") && text.contains("into your graveyard")
        || text.contains("from your graveyard") && text.contains(" their library");
    let single = ["from a graveyard", "from an opponent's graveyard"]
        .iter()
        .any(|words| text.contains(words));
    let several = any(ability, &|map| {
        let more = |v: Option<&Value>| {
            v.is_some_and(|max| *max != 1 && *max != serde_json::json!({"LITERAL":1}))
        };
        let grave =
            |v: Option<&Value>| v.is_some_and(|s| s["zones"] == serde_json::json!(["GRAVEYARD"]));
        more(map.get("max")) && grave(map.get("selector"))
            || grave(map.get("objects")) && map.get("choice").is_some_and(|c| more(c.get("max")))
    });
    !astray && !foreign && !(single && several)
}

/// "Each player [...] for each [object] they control": everyone has a number of their own.
fn counted(text: &str, ability: &Value) -> bool {
    let theirs = [" their ", " they "].iter().any(|word| text.contains(word));
    let yours = [" you ", " your "].iter().any(|word| text.contains(word));
    !theirs
        || yours
        || !any(ability, &|map| {
            let group = map
                .get("player")
                .is_some_and(|p| p.get("players").is_some() || p["ref"] == "EACH_OPPONENT");
            group
                && ["count", "amount"].iter().any(|field| {
                    map.get(*field)
                        .is_some_and(|n| n.to_string().contains("\"CONTROLLER\""))
                })
        })
}

/// "That creature" for what an event is about, where that needn't be a creature.
fn nouns(text: &str, ability: &Value) -> bool {
    let subject = &ability["trigger"]["event"]["subject"];
    let lifeless = any(subject, &|map| {
        map.get("pred").is_some_and(|p| p == "HAS_CARD_TYPE")
            && map
                .get("value")
                .is_some_and(|v| LIFELESS.iter().any(|name| v["name"] == *name))
    }) && !any(subject, &|map| {
        map.get("pred")
            .is_some_and(|p| p == "IS_CREATURE" || p == "HAS_SUBTYPE")
    });
    !lifeless
        || text.contains("target")
        || !(text.contains("that creature") || text.contains("those creatures"))
}

/// Only an ability of its own kind can be granted: instructions alone aren't one.
fn granted(ability: &Value) -> bool {
    let plain = |v: &Value| v["kind"] == "SPELL";
    !any(ability, &|map| {
        map.get("ability").is_some_and(plain)
            || map
                .get("abilities")
                .and_then(Value::as_array)
                .is_some_and(|all| all.iter().any(plain))
    })
}

/// A static ability has no X of its own, and a bonus can't depend on what it changes.
fn steady(ability: &Value) -> bool {
    let measures = |v: Option<&Value>| {
        v.is_some_and(|v| {
            let text = v.to_string();
            ["\"POWER\"", "\"TOUGHNESS\"", "totalPower"]
                .iter()
                .any(|word| text.contains(word))
        })
    };
    !any(ability, &|map| {
        map.get("value").is_some_and(|v| v == "X")
            || map
                .get("modification")
                .is_some_and(|m| m["op"] == "MODIFY_PT")
                && (measures(map.get("affected")) || measures(map.get("modification")))
    })
}
