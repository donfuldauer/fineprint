// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords that the host cannot play, found wherever a definition has or grants them
//! (REQ-DSL-014, REQ-ING-016).
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// The keywords the host cannot play, and why.
const UNPLAYABLE: [(&str, &str); 3] = [
    // CR 702.193a. A legacy cost-only macro cannot supply an effect.
    ("POWER_UP", "the effect of a power-up ability"),
    // CR 702.178a, 702.186b. The layers have no conditional static ability.
    ("MAX_SPEED", "an ability only while the speed is 4"),
    ("INFINITY", "an ability only while harnessed"),
];

/// The deepest nesting that is searched. The parser allows 127 levels of JSON; an expansion adds
/// a few for each keyword inside another.
const MAX_DEPTH: usize = 512;

/// `text` as a keyword id: "power-up" is `POWER_UP` and "∞" is `INFINITY`.
fn id_of(text: &str) -> String {
    let words = text.trim().replace('\u{221e}', "INFINITY");
    let id: String = words
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    id.trim_matches('_').to_owned()
}

fn fault(id: &str) -> Option<String> {
    UNPLAYABLE
        .iter()
        .find(|(k, _)| *k == id)
        .map(|(k, why)| format!("{k} is unsupported: {why}"))
}

/// The fault of an ability phrase of an inline token. Text can follow the keyword.
fn phrase_fault(text: &str) -> Option<String> {
    let id = id_of(text);
    UNPLAYABLE
        .iter()
        .find(|(k, _)| {
            id.strip_prefix(k)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
        })
        .and_then(|(k, _)| fault(k))
}

/// `v` without the ability ids, which an expansion rewrites.
fn anonymous(v: &Value) -> Value {
    match v {
        Value::Object(map) => map
            .iter()
            .filter(|(key, _)| *key != "abilityId")
            .map(|(key, v)| (key.clone(), anonymous(v)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(items) => items.iter().map(anonymous).collect(),
        other => other.clone(),
    }
}

fn playable_power_up(params: Option<&Value>) -> bool {
    let Some(params) = params.filter(|p| p.get("ability").is_some()) else {
        return false;
    };
    let mut k = KeywordInstanceAST::new(AbilityBase::new("check".to_owned()), "POWER_UP");
    k.params = serde_json::from_value(params.clone()).ok();
    super::combat::ALL_KEYWORDS.expand(&k).is_ok_and(|e|matches!(e.abilities.first(),
        Some(fineprint_dsl::ability::AbilityAST::Activated(a)) if !a.effect.is_empty() && super::instructions::unsupported_in_script(&a.effect,a.modes.as_ref()).is_none()
    ))
}

/// A search through everything a definition states. A keyword that was searched is not searched
/// again: its parameters occur in its expansion too, so nested keywords would double the work at
/// each level, and card data is untrusted.
#[derive(Default)]
struct Search {
    seen: BTreeSet<String>,
}

impl Search {
    fn value(&mut self, v: &Value, depth: usize) -> Option<String> {
        if depth > MAX_DEPTH {
            return Some("abilities are nested too deeply".into());
        }
        match v {
            Value::Object(map) => self.object(map, depth),
            Value::Array(items) => items.iter().find_map(|v| self.value(v, depth + 1)),
            _ => None,
        }
    }

    fn object(&mut self, map: &Map<String, Value>, depth: usize) -> Option<String> {
        let text = |key: &str| map.get(key).and_then(Value::as_str);
        // Only an ability and ADD_KEYWORD give the keyword. A predicate, a rule parameter or an
        // event filter merely names it.
        let gives = text("kind") == Some("KEYWORD") || text("op") == Some("ADD_KEYWORD");
        if gives && let Some(name) = text("keyword") {
            return self.keyword(name, map.get("params"), depth);
        }
        if text("op") == Some("REMOVE_KEYWORD") {
            return None;
        }
        // The abilities of a token that an instruction describes are phrases (CR 111.3).
        let phrases = ["inline", "except"]
            .into_iter()
            .filter_map(|key| map.get(key)?.as_object())
            .flat_map(|spec| ["abilities", "addAbilities"].map(|key| spec.get(key)))
            .flatten()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(Value::as_str);
        phrases
            .into_iter()
            .find_map(phrase_fault)
            .or_else(|| map.values().find_map(|v| self.value(v, depth + 1)))
    }

    fn keyword(&mut self, name: &str, params: Option<&Value>, depth: usize) -> Option<String> {
        let id = id_of(name);
        if let Some(fault) = fault(&id) {
            // CR-127. Only the validated typed body supplies a playable
            // activation. Still scan it recursively for unsupported grants.
            if id != "POWER_UP" || !playable_power_up(params) {
                return Some(fault);
            }
        }
        let given = params.map(anonymous).unwrap_or_default();
        if !self.seen.insert(format!("{id}{given}")) {
            return None;
        }
        if let Some(found) = params.and_then(|p| self.value(p, depth + 1)) {
            return Some(found);
        }
        let mut k = KeywordInstanceAST::new(AbilityBase::new("search".to_owned()), name);
        k.params = params.and_then(|p| serde_json::from_value(p.clone()).ok());
        // An invalid keyword is reported elsewhere.
        super::combat::ALL_KEYWORDS
            .expand(&k)
            .ok()?
            .abilities
            .iter()
            .filter_map(|a| serde_json::to_value(a).ok())
            .find_map(|v| self.value(&v, depth + 1))
    }
}

/// Why the host cannot play `d`, if it has or grants, on any face, a keyword that the host cannot
/// play. Such a card is reported as unsupported instead of being played without the ability.
pub(crate) fn unplayable_keyword(d: &CardDefinitionDSL) -> Option<String> {
    let mut search = Search::default();
    d.faces
        .iter()
        .flat_map(|f| &f.abilities)
        .filter_map(|a| serde_json::to_value(a).ok())
        .find_map(|v| search.value(&v, 0))
}
