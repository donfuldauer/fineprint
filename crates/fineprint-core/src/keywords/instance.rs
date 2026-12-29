// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Whether a keyword that a definition gives to an object can work (REQ-ING-007, REQ-ING-008,
//! REQ-DSL-014). Registration and play use the same function, so they can't disagree.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use fineprint_dsl::ability::KeywordInstanceAST;
use fineprint_dsl::canonical::MAX_DEPTH;
use serde_json::{Value, json};

use super::{Expansion, KeywordError, KeywordMacro, KeywordRegistry};

/// The built-in macros ([`KeywordRegistry::with_all`]) as the engine uses them: every instance is
/// written out ([`normalized`]) before its macro reads it, so a keyword that registration accepts
/// in a short form means the same wherever it is expanded (REQ-DSL-014).
///
/// Code of this crate expands keywords only through [`ALL_KEYWORDS`]. `clippy.toml` disallows the
/// methods of [`KeywordRegistry`] that take an instance as it is written.
#[derive(Debug)]
pub(crate) struct EngineKeywords(pub(super) KeywordRegistry);

/// The built-in macros. They are immutable; custom registries remain independent.
pub(crate) static ALL_KEYWORDS: LazyLock<EngineKeywords> =
    LazyLock::new(|| EngineKeywords(KeywordRegistry::with_all()));

impl EngineKeywords {
    /// [`KeywordRegistry::get`].
    pub(crate) fn get(&self, id: &str) -> Option<&KeywordMacro> {
        self.0.get(id)
    }

    /// [`KeywordRegistry::ids`].
    #[cfg(test)]
    pub(crate) fn ids(&self) -> Vec<&'static str> {
        self.0.ids()
    }

    /// [`KeywordRegistry::iter`].
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &KeywordMacro> {
        self.0.iter()
    }

    /// [`KeywordRegistry::expand`] of the instance written out.
    pub(crate) fn expand(&self, k: &KeywordInstanceAST) -> Result<Expansion, KeywordError> {
        self.0.expand(&normalized(k))
    }

    /// [`KeywordRegistry::expand_all`] of the instances written out. Two forms of the same
    /// parameters are the same parameters.
    pub(crate) fn expand_all(&self, ks: &[KeywordInstanceAST]) -> Result<Expansion, KeywordError> {
        let ks: Vec<_> = ks.iter().map(normalized).collect();
        self.0.expand_each(ks.iter().map(AsRef::as_ref))
    }
}

/// The cost that the compact mana string `mana` stands for.
fn pay_mana(mana: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": mana})
}

/// The parameter of a short form, the parameter that its macro takes instead, and the value of
/// that one. `None` if there is nothing to write out, also for what no macro can read.
fn long_form(
    keyword: &str,
    params: &BTreeMap<String, Value>,
) -> Option<(&'static str, &'static str, Value)> {
    if keyword == "ENCHANT" {
        let short = params.get("what")?.as_str() == Some("CREATURE");
        let creature = || json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
        return (short && !params.contains_key("object")).then(|| ("what", "object", creature()));
    }
    let written = |cost: &Value| match (keyword, cost) {
        ("WARD" | "EQUIP" | "DISGUISE" | "PLOT" | "FORETELL", Value::String(mana)) => {
            Some(json!([pay_mana(mana)]))
        }
        ("PLOT" | "FORETELL", one @ Value::Object(_)) => Some(json!([one])),
        ("MORPH" | "SUSPEND", Value::String(mana)) => Some(pay_mana(mana)),
        ("MORPH" | "SUSPEND", Value::Array(costs)) => match costs.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            // All of them are paid, which is what a composite cost says.
            several => Some(json!({"cost": "COMPOSITE", "costs": several})),
        },
        _ => None,
    };
    Some(("cost", "cost", written(params.get("cost")?)?))
}

/// Whether more than `levels` arrays and objects are open at some place in `value`. Recurses at
/// most `levels` deep itself.
fn deeper_than(value: &Value, levels: usize) -> bool {
    let inner = |v: &Value| levels == 0 || deeper_than(v, levels - 1);
    match value {
        Value::Array(items) => levels == 0 || items.iter().any(inner),
        Value::Object(map) => levels == 0 || map.values().any(inner),
        _ => false,
    }
}

/// `k` with the short forms of a definition written out as its macro takes them (REQ-DSL-014,
/// REQ-ING-010a). Only what is expanded or read: a definition keeps the form it is written in, and
/// with it its hash.
///
/// - The enchant restriction `{"what": "CREATURE"}` (CR 702.5a).
/// - A cost as a compact mana string: ward, equip, and the special actions morph, disguise,
///   suspend, plot and foretell (CR 116.2).
/// - The cost of a special action as one cost or a list, whichever the macro doesn't take.
/// - The keyword that a counter of a keyword variant gives (CR 122.1b).
///
/// Cloning a parameter recurses over its nesting. A definition can't be deeper than
/// [`MAX_DEPTH`] (hash, decoder), but a caller of a public function such as
/// `support::smoke::plan` can pass a value of its own: such an instance stays as it is.
pub(crate) fn normalized(k: &KeywordInstanceAST) -> Cow<'_, KeywordInstanceAST> {
    // CR 122.1b, 702.11d.
    if let Some(printed) = super::counter_variant::printed_form(k) {
        return Cow::Owned(printed);
    }
    let Some(params) = &k.params else {
        return Cow::Borrowed(k);
    };
    if params.values().any(|v| deeper_than(v, MAX_DEPTH)) {
        return Cow::Borrowed(k);
    }
    let Some((short, long, value)) = long_form(&k.keyword, params) else {
        return Cow::Borrowed(k);
    };
    let mut out = KeywordInstanceAST::new(k.base.clone(), k.keyword.clone());
    let others = params.iter().filter(|(name, _)| *name != short);
    let others = others.map(|(name, v)| (name.clone(), v.clone()));
    out.params = Some(others.chain([(long.to_owned(), value)]).collect());
    Cow::Owned(out)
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
/// the parameters that [`normalized`] writes out. Whether the name is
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
    let expanded = ALL_KEYWORDS.expand(k);
    expanded.map(drop).map_err(|e| e.to_string())
}
