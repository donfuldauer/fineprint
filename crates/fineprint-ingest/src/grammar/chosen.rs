// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! "The chosen type" (REQ-ING-005, REQ-DSL-011). CR 607.2d: one ability of a card chooses a word as
//! the card enters and its other abilities read it. This module compiles the choices of a type from
//! a closed list, and links the abilities that read the word to the one that chooses it.

use super::ParsedAbility;
use fineprint_dsl::ability::{AbilityAST, ReplacementOp};
use fineprint_dsl::choice::ChoiceKind;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

/// The card types that a player can choose (CR 205.2a).
pub(super) const CARD_TYPES: [&str; 9] = [
    "Artifact",
    "Battle",
    "Creature",
    "Enchantment",
    "Instant",
    "Kindred",
    "Land",
    "Luminary",
    "Sorcery",
];
/// Those that a permanent can have.
const PERMANENT_TYPES: [&str; 6] = [
    "Artifact",
    "Battle",
    "Creature",
    "Enchantment",
    "Land",
    "Luminary",
];
/// The memory key of the word.
const TYPE: &str = "chosenType";
/// The key of a basic land type that sets the type of the land itself.
const LAND_TYPE: &str = "chosenLandType";

/// The key of the second of two chosen types.
const SECOND_TYPE: &str = "chosenType2";

/// Whether `ast` stores or reads the basic land type under its own key. The setting ability can
/// name another key instead, that of the second chosen type.
pub(super) fn names_land_choice(ast: &[AbilityAST]) -> bool {
    let other = format!("\"{LAND_TYPE}\":\"{SECOND_TYPE}\"");
    ast.iter().any(|a| {
        serde_json::to_string(a).is_ok_and(|text| {
            text.replace(&other, "")
                .contains(&format!("\"{LAND_TYPE}\""))
        })
    })
}

/// The kind and the closed list of a choice of a type: "a card type other than land",
/// "artifact, creature, or sorcery", "a land type".
pub(super) fn type_choice(text: &str) -> Option<Value> {
    let domain = text.strip_prefix("choose ")?;
    let capital = |word: &str| {
        let mut name = word.to_owned();
        name.get_mut(..1)?.make_ascii_uppercase();
        Some(name)
    };
    let list = |words: &str| {
        words
            .replace(", or ", ", ")
            .replace(" or ", ", ")
            .split(", ")
            .map(capital)
            .collect::<Option<Vec<_>>>()
    };
    let owned = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let (kind, names) = if let Some(rest) = domain.strip_prefix("a card type") {
        let mut names = owned(&CARD_TYPES);
        if !rest.is_empty() {
            for name in list(rest.strip_prefix(" other than ")?)? {
                let at = names.iter().position(|n| *n == name)?;
                names.remove(at);
            }
        }
        ("CARD_TYPE", names)
    } else if domain == "a permanent type" {
        ("CARD_TYPE", owned(&PERMANENT_TYPES))
    } else {
        let vocab = RulesVocabulary::bundled().ok()?;
        let all = |of: &str| vocab.subtypes_of(of).map(str::to_owned).collect::<Vec<_>>();
        match domain {
            "a land type" => ("CREATURE_TYPE", all("Land")),
            "a basic land type" => (
                "CREATURE_TYPE",
                owned(&["Plains", "Island", "Swamp", "Mountain", "Forest"]),
            ),
            "a luminary type" => ("CREATURE_TYPE", all("Luminary")),
            _ => {
                let names = list(domain)?;
                if names.len() < 2 {
                    return None;
                }
                if names.iter().all(|n| CARD_TYPES.contains(&n.as_str())) {
                    ("CARD_TYPE", names)
                } else if ["Creature", "Land"]
                    .iter()
                    .any(|of| names.iter().all(|n| vocab.is_subtype_of(of, n)))
                {
                    ("CREATURE_TYPE", names)
                } else {
                    return None;
                }
            }
        }
    };
    (!names.is_empty()).then(|| {
        json!({"op":"CHOOSE","choice":{"chooser":{"ref":"CONTROLLER"},"kind":kind,
            "candidates":{"ENUM":names}},"store":TYPE})
    })
}

/// Every object of `v`, depth first.
fn walk(v: &mut Value, edit: &mut impl FnMut(&mut serde_json::Map<String, Value>)) {
    match v {
        Value::Array(items) => items.iter_mut().for_each(|v| walk(v, edit)),
        Value::Object(map) => {
            edit(map);
            map.values_mut().for_each(|v| walk(v, edit));
        }
        _ => {}
    }
}

/// CR 608.2d. In the instructions `body` of a choice of a card type, "of the chosen type" asks for
/// a card type.
pub(super) fn card_types(choice: &Value, body: &mut [Value]) {
    if choice["kind"] == "CARD_TYPE" {
        for step in body {
            walk(step, &mut |map| {
                if map.get("pred").is_some_and(|p| p == "HAS_SUBTYPE")
                    && map["value"]["chosen"] == "$chosenType"
                {
                    map.insert("pred".into(), json!("HAS_CARD_TYPE"));
                }
            });
        }
    }
}

/// CR 607.2d. The words that `ast` reads without choosing them itself become the words that the
/// source of the ability keeps. An ability that another object has, or whose cost removes its
/// source, doesn't have that word when it needs it.
pub(super) fn kept_words(ast: Vec<AbilityAST>, original: &str) -> Option<Vec<AbilityAST>> {
    fn keep(v: &mut Value, bound: Option<&str>) -> Option<()> {
        match v {
            Value::Array(items) => items.iter_mut().try_for_each(|v| keep(v, bound)),
            Value::Object(map) => {
                if map.get("op").is_some_and(|op| op == "ADD_ABILITY") {
                    let text = Value::Object(map.clone()).to_string();
                    return (!text.contains("\"$chosen")).then_some(());
                }
                if let Some(key) = map.get("chosen").and_then(Value::as_str)
                    && let Some(word) = key.strip_prefix('$').filter(|w| w.starts_with("chosen"))
                    && Some(key) != bound
                {
                    let word = json!(word);
                    map.clear();
                    map.insert("textToken".into(), word);
                    return Some(());
                }
                let own = map
                    .get("bind")
                    .and_then(Value::as_str)
                    .filter(|b| b.starts_with("$chosen"))
                    .map(str::to_owned);
                for (key, v) in map.iter_mut() {
                    let bound = own.as_deref().filter(|_| key == "body").or(bound);
                    keep(v, bound)?;
                }
                Some(())
            }
            _ => Some(()),
        }
    }
    if original.to_ascii_lowercase().contains(" of that ") {
        return None;
    }
    ast.into_iter()
        .map(|ability| {
            if !matches!(ability, AbilityAST::Activated(_) | AbilityAST::Triggered(_)) {
                return None;
            }
            let mut v = serde_json::to_value(&ability).ok()?;
            let gone = |cost: &Value| {
                matches!(cost["cost"].as_str(), Some(kind) if kind.contains("SACRIFICE") || kind.contains("EXILE"))
                    && cost.to_string().contains("\"SELF\"")
            };
            if v["cost"].as_array().is_some_and(|all| all.iter().any(gone)) {
                return None;
            }
            keep(&mut v, None)?;
            serde_json::from_value(v).ok()
        })
        .collect()
}

/// The choice that `line` makes as the card enters.
fn choice_of(line: &ParsedAbility) -> Option<(&str, ChoiceKind)> {
    line.ast.iter().find_map(|a| match a {
        AbilityAST::Replacement(a) => a.replace_with.iter().find_map(|op| match op {
            ReplacementOp::Choose { choice, store } => Some((store.as_str(), choice.kind)),
            _ => None,
        }),
        _ => None,
    })
}

/// CR 607.2d. Links the lines of a face that read its chosen type to the line that chooses it.
/// Returns the lines that read a word which no line chooses.
pub(super) fn link(lines: &mut [ParsedAbility]) -> Vec<usize> {
    let reads = |line: &ParsedAbility, words: &[&str]| {
        choice_of(line).is_none()
            && words
                .iter()
                .any(|word| super::clauses::mentions(&line.ast, word))
    };
    // A basic land type is kept under a key of its own only for the land that sets its own type.
    let types = [TYPE, "chosenSubtype"];
    if lines.iter().any(|line| reads(line, &types)) {
        for line in lines.iter_mut() {
            if let [AbilityAST::Replacement(a)] = line.ast.as_mut_slice() {
                for op in &mut a.replace_with {
                    if let ReplacementOp::Choose { store, .. } = op
                        && store == LAND_TYPE
                    {
                        TYPE.clone_into(store);
                    }
                }
            }
        }
    } else if lines
        .iter()
        .any(|line| choice_of(line).is_none() && names_land_choice(&line.ast))
    {
        for line in lines.iter_mut() {
            if let [AbilityAST::Replacement(a)] = line.ast.as_mut_slice() {
                for op in &mut a.replace_with {
                    if let ReplacementOp::Choose { store, choice } = op
                        && store == TYPE
                        && is_basic(choice)
                    {
                        LAND_TYPE.clone_into(store);
                    }
                }
            }
        }
    }
    let mut kinds: Vec<_> = lines
        .iter()
        .filter_map(choice_of)
        .filter(|(store, _)| *store == TYPE)
        .map(|(_, kind)| kind)
        .chain(
            (lines.iter())
                .filter(|line| {
                    pays_with_shared_type(line)
                        || line.ast.iter().any(super::statics::chooses_type_at_cast)
                })
                .map(|_| ChoiceKind::CreatureType),
        )
        .collect();
    // A noted creature type is kept like a chosen one.
    let notes = |line: &ParsedAbility| {
        let id = "native.choice.note_type";
        line.required_native.iter().any(|native| native == id)
    };
    if kinds.is_empty() && lines.iter().any(notes) {
        kinds.push(ChoiceKind::CreatureType);
    }
    if kinds.is_empty() {
        let keepers = lines.iter().filter(|line| keeps_chosen_type(line));
        kinds.extend(keepers.map(|_| ChoiceKind::CreatureType));
    }
    // A choice of two types keeps the second under a key of its own.
    let two = Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2));
    let second = lines.iter().flat_map(|line| &line.ast).any(|a| {
        matches!(a, AbilityAST::Replacement(a) if a.replace_with.iter().any(|op| {
            matches!(op, ReplacementOp::Choose { choice, store }
                if store == TYPE && choice.max == two)
        }))
    });
    let mut orphans = Vec::new();
    for (at, line) in lines.iter_mut().enumerate() {
        let Ok(mut v) = serde_json::to_value(&line.ast) else {
            continue;
        };
        let mut read = Vec::new();
        let mut lost = false;
        walk(&mut v, &mut |map| {
            lost |= !second && map.get(LAND_TYPE).is_some_and(|key| key == SECOND_TYPE);
            if let Some(word) = map.get("textToken").and_then(Value::as_str)
                && word.starts_with("chosen")
            {
                read.push(word.to_owned());
            }
            if kinds == [ChoiceKind::CardType]
                && map.get("pred").is_some_and(|p| p == "HAS_SUBTYPE")
                && map["value"]["textToken"] == TYPE
            {
                map.insert("pred".into(), json!("HAS_CARD_TYPE"));
            }
        });
        // Only one line can make the choice of a type.
        if lost || read.iter().any(|word| word == TYPE) && kinds.len() != 1 {
            orphans.push(at);
        } else if !read.is_empty()
            && let Ok(ast) = serde_json::from_value(v)
        {
            line.ast = ast;
        }
    }
    orphans
}

/// CR 607.2d. Whether an instruction of the line has a creature type chosen and keeps it.
fn keeps_chosen_type(line: &super::ParsedAbility) -> bool {
    let Ok(mut v) = serde_json::to_value(&line.ast) else {
        return false;
    };
    let mut found = false;
    walk(&mut v, &mut |map| {
        let params = map.get("params");
        found |= map.get("id").is_some_and(|id| id == "native.choice.store")
            && params.is_some_and(|p| p["store"] == TYPE && p["choice"]["kind"] == "CREATURE_TYPE");
    });
    found
}

/// CR 601.2b, 607.2d. Whether the line is a cost paid by several objects of one creature type: that
/// type is kept as the chosen one.
fn pays_with_shared_type(line: &super::ParsedAbility) -> bool {
    let Ok(mut v) = serde_json::to_value(&line.ast) else {
        return false;
    };
    let mut found = false;
    walk(&mut v, &mut |map| {
        found |= map.get("cost").is_some_and(|c| c == "BEHOLD")
            && (map.get("group")).is_some_and(|g| g == "SHARED_CREATURE_TYPE");
    });
    found
}

fn is_basic(choice: &fineprint_dsl::choice::ChoiceSpec) -> bool {
    matches!(&choice.candidates, Some(fineprint_dsl::choice::ChoiceCandidates::Enum(names))
        if names.iter().all(|n| ["Plains", "Island", "Swamp", "Mountain", "Forest"].contains(&n.as_str())))
}
