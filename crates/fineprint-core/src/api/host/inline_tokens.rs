// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The check that every inline token and every granted keyword of a definition can be built,
//! whatever kind of ability creates it (REQ-ING-007, REQ-ING-009, REQ-ING-010a).
//!
//! The trial of the smoke test resolves only the spell, so it never creates the tokens and the
//! grants of the other abilities. This check builds each of them with the functions that play uses
//! and has no rules of its own about what a token or a keyword may say.
use super::tokens::token_card;
use crate::choice::{ChoiceError, Interrupt};
use crate::effects::inline_spec;
use crate::layers::statics::granted_keyword;
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST, Layer};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// The deepest nesting that is searched, as in [`super::keyword_grants`]. The parser allows 127
/// levels of JSON; an expansion adds a few for each keyword inside another.
const MAX_DEPTH: usize = 512;

/// The keywords that were expanded. The parameters of a keyword occur in its expansion too, so
/// without this record nested keywords would double the work at each level.
type Seen = BTreeSet<(String, String)>;

/// `params` as text, without the ability ids, which an expansion rewrites.
fn anonymous(params: Option<&Value>) -> String {
    let mut out = params.cloned().unwrap_or_default();
    let mut todo = vec![&mut out];
    while let Some(v) = todo.pop() {
        match v {
            Value::Object(map) => {
                map.remove("abilityId");
                todo.extend(map.values_mut());
            }
            Value::Array(items) => todo.extend(items),
            _ => {}
        }
    }
    out.to_string()
}

/// Builds the token that the instruction `map` describes, if it is one that does (CR 111.3).
fn build(map: &Map<String, Value>) -> Result<(), String> {
    if map.get("op").and_then(Value::as_str) != Some("CREATE_TOKEN") {
        return Ok(());
    }
    let Some(spec) = map.get("inline").and_then(Value::as_object) else {
        return Ok(());
    };
    let spec = spec.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let error = match inline_spec(&spec) {
        Ok(spec) => match token_card(&spec) {
            Ok(_) => return Ok(()),
            Err(e) => e,
        },
        Err(Interrupt::Error(e)) => e,
        Err(Interrupt::Pending(_)) => return Err("a token definition asks for a choice".into()),
    };
    Err(match error {
        ChoiceError::Procedure(why) => why,
        other => other.to_string(),
    })
}

/// Why play would refuse the continuous effect or the modification `map`, if it is one that would
/// make a match impossible to save (REQ-ING-008).
fn refused(map: &Map<String, Value>) -> Option<String> {
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    if text("op") == Some("ADD_KEYWORD") {
        let members = map.iter().filter(|(k, _)| *k != "op");
        let members = members.map(|(k, v)| (k.clone(), v.clone())).collect();
        return granted_keyword(&members).err();
    }
    // As `GameState::register_effect`.
    (text("type") == Some("CHAR")
        && text("layer") == Some(Layer::L7a.as_str())
        && map.get("isCDA") != Some(&Value::Bool(true)))
    .then(|| "an effect in layer 7a must define a characteristic".into())
}

/// The abilities that a keyword stands for, if `map` has or grants one that wasn't expanded yet.
fn expansion(map: &Map<String, Value>, seen: &mut Seen) -> Vec<Value> {
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    if text("kind") != Some("KEYWORD") && text("op") != Some("ADD_KEYWORD") {
        return vec![];
    }
    let Some(name) = text("keyword") else {
        return vec![];
    };
    let params = map.get("params");
    if !seen.insert((name.to_owned(), anonymous(params))) {
        return vec![];
    }
    let mut k = KeywordInstanceAST::new(AbilityBase::new("search".to_owned()), name);
    k.params = params.and_then(|p| serde_json::from_value(p.clone()).ok());
    // An unknown keyword is no matter of this check, and [`refused`] reports an invalid one.
    super::combat::ALL_KEYWORDS
        .expand(&k)
        .map(|e| e.abilities)
        .unwrap_or_default()
        .iter()
        .filter_map(|a| serde_json::to_value(a).ok())
        .collect()
}

/// Builds every inline token that `ability` states or a keyword in it stands for. The result is why
/// play would refuse another part of it, if it would.
fn check(ability: &AbilityAST, seen: &mut Seen) -> Result<Option<String>, String> {
    let root = serde_json::to_value(ability).map_err(|e| e.to_string())?;
    let mut fault = None;
    let mut todo = vec![(root, 0)];
    while let Some((v, depth)) = todo.pop() {
        if depth > MAX_DEPTH {
            return Err("abilities are nested too deeply".into());
        }
        match v {
            Value::Object(map) => {
                build(&map)?;
                fault = fault.or_else(|| refused(&map));
                todo.extend(expansion(&map, seen).into_iter().map(|v| (v, depth + 1)));
                todo.extend(map.into_iter().map(|(_, v)| (v, depth + 1)));
            }
            Value::Array(items) => todo.extend(items.into_iter().map(|v| (v, depth + 1))),
            _ => {}
        }
    }
    Ok(fault)
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a, CR 111.3. Refuses a definition with an inline token
/// that play could not build, or with a granted keyword or an effect that play refuses because the
/// match could not be saved with it, on any face and in any ability. The fault names the ability of
/// the card. A fault of a token is reported before the others.
pub(crate) fn check_inline_tokens(d: &CardDefinitionDSL) -> Result<(), String> {
    let mut seen = Seen::new();
    let mut first = None;
    for a in d.faces.iter().flat_map(|f| &f.abilities) {
        let named = |why: String| format!("{}: {why}", a.base().ability_id);
        let fault = check(a, &mut seen).map_err(named)?;
        first = first.or_else(|| fault.map(named));
    }
    first.map_or(Ok(()), Err)
}
