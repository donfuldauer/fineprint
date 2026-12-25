// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Whether a keyword that a definition gives to an object can work (REQ-ING-007, REQ-ING-008,
//! REQ-DSL-014). Registration and play use the same function, so they can't disagree.

use std::borrow::Cow;
use std::sync::LazyLock;

use fineprint_dsl::ability::KeywordInstanceAST;
use serde_json::{Value, json};

use super::KeywordRegistry;

/// The built-in macros ([`KeywordRegistry::with_all`]). They are immutable; custom registries
/// remain independent.
pub(crate) static ALL_KEYWORDS: LazyLock<KeywordRegistry> =
    LazyLock::new(KeywordRegistry::with_all);

/// The keywords whose `cost` the special actions of the host read as a compact mana string, one
/// cost or a list of costs, whichever of them the macro takes (CR 116.2).
const SPECIAL_ACTIONS: [&str; 5] = ["MORPH", "DISGUISE", "SUSPEND", "PLOT", "FORETELL"];

/// The cost that the compact mana string `mana` stands for.
fn pay_mana(mana: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": mana})
}

/// `k` with the short forms of a card definition written out as the macros take them: the enchant
/// restriction `{"what":"CREATURE"}`, and a compact mana string as the cost of plot, foretell and
/// equip (REQ-ING-010a).
pub(crate) fn normalized(k: &KeywordInstanceAST) -> Cow<'_, KeywordInstanceAST> {
    let Some(params) = &k.params else {
        return Cow::Borrowed(k);
    };
    let (param, value) = match k.keyword.as_str() {
        "ENCHANT"
            if params.get("what").and_then(Value::as_str) == Some("CREATURE")
                && !params.contains_key("object") =>
        {
            let creature = json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
            ("object", creature)
        }
        "PLOT" | "FORETELL" | "EQUIP" => match params.get("cost").and_then(Value::as_str) {
            Some(mana) => ("cost", json!([pay_mana(mana)])),
            None => return Cow::Borrowed(k),
        },
        _ => return Cow::Borrowed(k),
    };
    let mut out = k.clone();
    let params = out.params.get_or_insert_default();
    if param == "object" {
        params.remove("what");
    }
    params.insert(param.to_owned(), value);
    Cow::Owned(out)
}

/// The instances that must all expand for `k` to work: `k` itself or, for the keywords in
/// [`SPECIAL_ACTIONS`], one for each cost, in the shape that the macro takes.
fn readable(k: &KeywordInstanceAST) -> Vec<Cow<'_, KeywordInstanceAST>> {
    let cost = k.params.as_ref().and_then(|p| p.get("cost"));
    let costs = match cost {
        Some(cost) if SPECIAL_ACTIONS.contains(&k.keyword.as_str()) => match cost {
            Value::String(mana) => vec![pay_mana(mana)],
            Value::Array(costs) => costs.clone(),
            one => vec![one.clone()],
        },
        _ => vec![],
    };
    if costs.is_empty() {
        return vec![normalized(k)];
    }
    let single = matches!(k.keyword.as_str(), "MORPH" | "SUSPEND");
    costs
        .into_iter()
        .map(|cost| {
            let mut one = k.clone();
            let cost = if single { cost } else { json!([cost]) };
            one.params
                .get_or_insert_default()
                .insert("cost".to_owned(), cost);
            Cow::Owned(one)
        })
        .collect()
}

/// The registered keyword that the well-formed name `name` starts with, if `_` and more text
/// follow it: `WARD_2` starts with `WARD`. The longest one counts.
fn with_text(name: &str) -> Option<&str> {
    let of_name = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    // Another name is malformed, which the DSL reports (REQ-DSL-010).
    if !name.bytes().all(of_name) {
        return None;
    }
    name.rmatch_indices('_')
        .filter(|(at, _)| at + 1 < name.len())
        .map(|(at, _)| &name[..at])
        .find(|id| ALL_KEYWORDS.get(id).is_some())
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-014, CR 702. Why `k` can never work, if it can't: its macro
/// refuses the parameters, or its name is a keyword followed by text that no macro reads. The
/// reason holds the id of the keyword and the word "parameter".
///
/// A name that has nothing to do with a registered keyword is accepted, and so is every form of
/// the parameters that the host reads although the macro has another one. Whether the name is
/// well-formed is the DSL's decision.
pub(crate) fn check_instance(k: &KeywordInstanceAST) -> Result<(), String> {
    if ALL_KEYWORDS.get(&k.keyword).is_none() {
        return match with_text(&k.keyword) {
            Some(id) => Err(format!(
                "keyword {id}: its parameters cannot be given in a phrase or a name ({:?})",
                k.keyword
            )),
            None => Ok(()),
        };
    }
    readable(k)
        .iter()
        .try_for_each(|k| ALL_KEYWORDS.expand(k).map(|_| ()))
        .map_err(|e| e.to_string())
}
