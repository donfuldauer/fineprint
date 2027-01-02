// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What "other" means after an instruction that named an object (REQ-ING-005). The clause readers
//! read it as "other than this", which is right for an ability of a permanent. A resolving instant
//! or sorcery is never among the creatures that its words name (CR 400.1, 608.2), so there "other"
//! is other than the target of the spell or than the tokens that it has just created. The same
//! holds for damage that a target deals to "each other creature". A line whose "other" has no one
//! such antecedent is not read.

use super::{ParsedAbility, selection::exclude_source};
use fineprint_dsl::ability::AbilityAST;
use serde_json::{Map, Value, json};

/// What the "other" of one line can stand for, gathered from the spell as a whole.
#[derive(Default)]
pub(super) struct Antecedents {
    /// The slots of the single permanents that the lines so far target.
    objects: Vec<u64>,
}

/// Whether `text`, in lower case, has an "other" that isn't the word of "other than …".
fn says_other(text: &str) -> bool {
    text.match_indices("other ")
        .any(|(at, word)| !text[at + word.len()..].starts_with("than "))
}

fn on_battlefield(selector: &Value) -> bool {
    selector["zones"] == json!(["BATTLEFIELD"])
}

impl Antecedents {
    /// Takes note of the targets of `node`, a spell ability or one of its modes.
    fn note(&mut self, node: &Value) {
        for slot in node["targets"].as_array().into_iter().flatten() {
            if slot["max"] == 1
                && on_battlefield(&slot["selector"])
                && let Some(n) = slot["slot"].as_u64()
            {
                self.objects.push(n);
            }
        }
    }

    /// The nodes of `line` with each "other" bound to what it is other than, or `None` if that
    /// can't be told. `text` is the printed line and `spell` says that the card is an instant or
    /// sorcery.
    pub(super) fn bind(
        &mut self,
        line: &ParsedAbility,
        text: &str,
        spell: bool,
    ) -> Option<Vec<AbilityAST>> {
        let text = text.to_ascii_lowercase();
        let mut out = Vec::with_capacity(line.ast.len());
        for ability in &line.ast {
            let mut node = serde_json::to_value(ability).ok()?;
            let before = node.clone();
            let other = says_other(&text);
            if other {
                damage_source(&mut node);
            }
            if spell && matches!(ability, AbilityAST::Spell(_)) {
                self.scope(&mut node, &text, other)?;
                let modes = node
                    .pointer_mut("/modes/modes")
                    .and_then(Value::as_array_mut);
                for mode in modes.into_iter().flatten() {
                    self.scope(mode, &text, other)?;
                }
            }
            out.push(if node == before {
                ability.clone()
            } else {
                serde_json::from_value(node).ok()?
            });
        }
        Some(out)
    }

    /// Reads one spell ability or mode, whose text says "other" if `other`.
    fn scope(&mut self, node: &mut Value, text: &str, other: bool) -> Option<()> {
        // CR 115.3, 601.2c. "Up to one other target creature" differs from the target before it.
        if text.contains("other target ") {
            let slots = node.get_mut("targets").and_then(Value::as_array_mut);
            // Whether the slot before is one mandatory target, which "previous" needs.
            let mut after_one = false;
            for slot in slots.into_iter().flatten() {
                let follows = after_one;
                after_one = slot["min"] == 1 && slot["max"] == 1 && slot.get("previous").is_none();
                if !follows {
                    continue;
                }
                // Not by index, which would add the key to a selector without conditions.
                let excluded = slot
                    .pointer_mut("/selector/conditions")
                    .and_then(Value::as_array_mut)
                    .and_then(|list| {
                        let at = list.iter().position(|c| *c == exclude_source())?;
                        Some(list.remove(at))
                    });
                if excluded.is_some() && slot.get("previous").is_none() {
                    slot["previous"] = json!("DIFFERENT");
                }
            }
        }
        self.note(node);
        let Some(steps) = node.get_mut("effect").filter(|_| other) else {
            return Some(());
        };
        if !mentions_own(steps, None) {
            return Some(());
        }
        let other = match self.objects.as_slice() {
            [slot] => json!({"pred":"SAME_AS","ref":"TARGET","slot":slot}),
            [] => {
                // CR 608.2c. Other than the tokens that the spell has just created, or else
                // other than a group that it names, which can't be told. Alone, "other" leaves
                // out only the spell, which is no such permanent.
                let grouped = names_group(steps);
                let token = steps
                    .as_array_mut()?
                    .iter_mut()
                    .find(|step| step["op"] == "CREATE_TOKEN");
                let Some(token) = token else {
                    return (!grouped).then_some(());
                };
                let modifiers = token
                    .as_object_mut()?
                    .entry("modifiers")
                    .or_insert_with(|| Value::Object(Map::new()));
                if modifiers["rememberAs"].is_null() {
                    modifiers["rememberAs"] = json!("action.other.created");
                }
                json!({"pred":"SAME_AS","ref":"REMEMBERED","key":modifiers["rememberAs"]})
            }
            _ => return None,
        };
        replace_own(steps, None, &other);
        Some(())
    }
}

/// Whether the conditions of `map` leave the source out of a group of the battlefield. `zones` is
/// what the groups around it say about that.
fn own_group(map: &Map<String, Value>, zones: Option<bool>) -> bool {
    let Some(list) = map.get("conditions").and_then(Value::as_array) else {
        return false;
    };
    list.contains(&exclude_source())
        && zones.unwrap_or_else(|| {
            list.iter()
                .any(|c| matches!(c["pred"].as_str(), Some("IS_CREATURE" | "IS_PERMANENT")))
        })
}

fn zones_of(map: &Map<String, Value>, outer: Option<bool>) -> Option<bool> {
    map.get("zones").map_or(outer, |zones| {
        Some(
            zones
                .as_array()
                .is_some_and(|z| z.contains(&json!("BATTLEFIELD"))),
        )
    })
}

/// Records of the turn and granted abilities keep their own words.
fn apart(map: &Map<String, Value>) -> bool {
    map.contains_key("HISTORY") || map.contains_key("abilityId")
}

fn mentions_own(v: &Value, zones: Option<bool>) -> bool {
    match v {
        Value::Array(items) => items.iter().any(|v| mentions_own(v, zones)),
        Value::Object(map) if !apart(map) => {
            let zones = zones_of(map, zones);
            own_group(map, zones) || map.values().any(|v| mentions_own(v, zones))
        }
        _ => false,
    }
}

/// Whether an instruction names a group of the battlefield without leaving the source out.
fn names_group(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().any(names_group),
        Value::Object(map) if !apart(map) => {
            let group = zones_of(map, None) == Some(true)
                && !map
                    .get("conditions")
                    .and_then(Value::as_array)
                    .is_some_and(|list| list.contains(&exclude_source()));
            group || map.values().any(names_group)
        }
        _ => false,
    }
}

fn replace_own(v: &mut Value, zones: Option<bool>, other: &Value) {
    match v {
        Value::Array(items) => items.iter_mut().for_each(|v| replace_own(v, zones, other)),
        Value::Object(map) if !apart(map) => {
            let zones = zones_of(map, zones);
            if own_group(map, zones)
                && let Some(list) = map.get_mut("conditions").and_then(Value::as_array_mut)
            {
                for condition in list.iter_mut().filter(|c| **c == exclude_source()) {
                    condition["condition"] = other.clone();
                }
            }
            map.values_mut().for_each(|v| replace_own(v, zones, other));
        }
        _ => {}
    }
}

/// "Each other creature" after a target that deals the damage: other than that one.
fn damage_source(v: &mut Value) {
    match v {
        Value::Array(items) => items.iter_mut().for_each(damage_source),
        Value::Object(map) => {
            if map.get("op").is_some_and(|op| op == "DEAL_DAMAGE")
                && map.get("source").is_some_and(|s| s["ref"] == "TARGET")
            {
                let mut source = map["source"].clone();
                source["pred"] = json!("SAME_AS");
                if let Some(recipients) = map.get_mut("recipients") {
                    replace_own(recipients, None, &source);
                }
            }
            map.values_mut().for_each(damage_source);
        }
        _ => {}
    }
}
