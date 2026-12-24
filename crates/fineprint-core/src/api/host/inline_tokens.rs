// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The check that every token instruction of a definition can be read and its token built, and that
//! every granted keyword can be built, as far as the definition alone tells, whatever kind of
//! ability holds it (REQ-ING-007, REQ-ING-009, REQ-ING-010a).
//!
//! The trial of the smoke test resolves only the spell, so it never creates the tokens and the
//! grants of the other abilities. This check builds each of them with the functions that play uses
//! and has no rules of its own about what a token or a keyword may say.
use super::tokens::{check_copy, token_card};
use crate::choice::{DefinitionError, Interrupt};
use crate::effects::{check_modifiers, copy_exceptions, inline_spec};
use crate::layers::statics::granted_keyword;
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST, Layer};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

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

/// What `map` says in its member `key`, if that is an object.
fn member(map: &Map<String, Value>, key: &str) -> Option<BTreeMap<String, Value>> {
    let members = map.get(key)?.as_object()?;
    Some(
        members
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

/// Whether the instruction `map` copies the object that a paradigm ability captured
/// (`World::resolve_spell_keyword`).
fn of_paradigm(map: &Map<String, Value>) -> bool {
    map.get("of")
        .and_then(|of| of.get("var"))
        .and_then(Value::as_str)
        == Some(super::spell_keywords::PARADIGM_OBJECT)
}

/// Reads the instruction `map` as play does, if it is one that creates tokens, and builds the
/// token that it describes (CR 111.3, 111.10, 707.9). A `tokenDef` depends on what else is
/// registered, so it is left to play.
fn build(map: &Map<String, Value>) -> Result<(), Interrupt> {
    match map.get("op").and_then(Value::as_str) {
        Some("CREATE_TOKEN") => {
            if let Some(modifiers) = member(map, "modifiers") {
                check_modifiers(&modifiers)?;
            }
            if let Some(spec) = member(map, "inline") {
                token_card(&inline_spec(&spec)?)?;
            }
        }
        Some("CREATE_PREDEFINED_TOKEN") => {
            if let Some(kind) = map.get("kind").and_then(Value::as_str)
                && let Ok(vocabulary) = RulesVocabulary::bundled()
                && vocabulary.token(kind).is_none()
            {
                let why = format!("unknown predefined token `{kind}`");
                return Err(DefinitionError::new(why).into());
            }
        }
        // CR 702.192a. Its own procedure makes the copy of a paradigm spell, which is no token.
        Some("CREATE_COPY_TOKEN") if !of_paradigm(map) => {
            if let Some(except) = member(map, "except") {
                check_copy(&copy_exceptions(&except)?)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Why `build` failed.
fn reason(e: Interrupt) -> String {
    match e {
        Interrupt::Error(e) => e.explain(),
        Interrupt::Pending(_) => "a token definition asks for a choice".into(),
    }
}

/// Why play would leave out the continuous effect or the modification `map`, if it is a granted
/// keyword that can't work or an effect that would make a match impossible to save (REQ-ING-008).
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
    // [`refused`] reports a grant that can't work, and planning a printed keyword that can't.
    super::combat::ALL_KEYWORDS
        .expand(&k)
        .map(|e| e.abilities)
        .unwrap_or_default()
        .iter()
        .filter_map(|a| serde_json::to_value(a).ok())
        .collect()
}

/// Reads every token instruction that `ability` states or a keyword in it stands for. The result is why
/// play would leave out another part of it, if it would.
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
                build(&map).map_err(reason)?;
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

/// REQ-ING-007, REQ-ING-008, REQ-ING-010a, CR 111.3. Refuses a definition with a token instruction
/// that play could not carry out, or with a granted keyword or an effect that play leaves out because
/// it can't work or the match could not be saved with it, on any face and in any ability. The fault
/// names the ability of the card. A fault of a token is reported before the others.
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
