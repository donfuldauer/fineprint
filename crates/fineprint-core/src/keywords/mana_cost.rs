// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords that an effect gives to cards with a cost "equal to its mana cost" (REQ-DSL-014;
//! CR 118.9, 118.6): `costFromMana` in place of `cost`, with an optional `reduceGeneric`
//! (miracle also calls it `reduce`). The cost
//! is filled in from the evaluated card, so every reader of the ability sees a fixed cost.

use fineprint_dsl::ability::{AbilityAST, KeywordInstanceAST};
use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
use serde_json::{Value, json};

const FLAG: &str = "costFromMana";
/// As [`FLAG`], for a cost of as much generic mana as the mana value of the object that gets the
/// keyword: `costFromManaValue`, for EQUIP.
const VALUE_FLAG: &str = "costFromManaValue";
const LESS: &str = "reduceGeneric";
/// The name that miracle has for [`LESS`].
const MIRACLE_LESS: &str = "reduce";

/// The keywords with one mana cost that is filled in here. FLASHBACK and ESCAPE read the flag
/// themselves, as part of their own definition.
const FILLED: [&str; 12] = [
    "BEAM_ME_UP",
    "BLITZ",
    "EMBALM",
    "EMERGE",
    "ENCORE",
    "ETERNALIZE",
    "FORETELL",
    "HARMONIZE",
    "MADNESS",
    "MIRACLE",
    "PLOT",
    "UNEARTH",
];

/// Whether the cost of `k` is still to be filled in.
fn open_cost(k: &KeywordInstanceAST) -> bool {
    let has = |flag| k.params.as_ref().is_some_and(|p| p.contains_key(flag));
    FILLED.contains(&k.keyword.as_str()) && has(FLAG) || k.keyword == "EQUIP" && has(VALUE_FLAG)
}

/// CR 202.3, 107.3g. The mana value of an object with this mana cost, X being 0.
fn value_of(mana: Option<&ManaCostDSL>) -> u32 {
    let context = crate::objects::ManaValueContext::OffStack;
    let symbols = mana.map_or(&[][..], ManaCostDSL::symbols).iter();
    let value = symbols.map(|s| crate::objects::symbol_mana_value(*s, context));
    u32::try_from(value.sum::<i64>()).unwrap_or(0)
}

/// `k` with the cost that a card with `mana` gives it. `None` for a card without a mana cost and
/// for parameters that can't be read.
fn filled(k: &KeywordInstanceAST, mana: Option<&ManaCostDSL>) -> Option<KeywordInstanceAST> {
    let mut k = k.clone();
    let params = k.params.as_mut()?;
    if let Some(flag) = params.remove(VALUE_FLAG) {
        if flag != true || params.contains_key("cost") {
            return None;
        }
        let cost = mana_cost_param(&k.keyword, &json!(format!("{{{}}}", value_of(mana))));
        params.insert("cost".into(), cost);
        return Some(k);
    }
    if params.remove(FLAG)? != true || params.contains_key("cost") {
        return None;
    }
    let own = (k.keyword == "MIRACLE").then_some(MIRACLE_LESS);
    let less = match (params.remove(LESS), own.and_then(|key| params.remove(key))) {
        (Some(_), Some(_)) => return None,
        (one, other) => one.or(other),
    };
    let mut less = match less {
        None => 0,
        Some(n) => u32::try_from(n.as_u64()?).ok().filter(|n| *n > 0)?,
    };
    let symbols = mana?.symbols().iter().map(|s| match s {
        ManaSymbol::Generic(n) => {
            let off = less.min(*n);
            less -= off;
            ManaSymbol::Generic(*n - off)
        }
        other => *other,
    });
    let mana = ManaCostDSL::new(symbols.collect()).ok()?;
    let cost = mana_cost_param(&k.keyword, &json!(mana));
    params.insert("cost".into(), cost);
    Some(k)
}

/// The parameter `cost` of `keyword` for paying `mana`: one cost, or a list for a keyword that
/// takes a list.
pub(crate) fn mana_cost_param(keyword: &str, mana: &Value) -> Value {
    let one = json!({"cost":"PAY_MANA","mana":mana});
    let list = super::ALL_KEYWORDS.get(keyword).is_some_and(|k| {
        let mut params = k.params.iter();
        params.any(|p| p.name == "cost" && p.kind == super::ParamKind::CostList) // guard-allow: card-branch (a parameter of a keyword)
    });
    if list { json!([one]) } else { one }
}

/// CR 118.6. The ability `a` as a card with the mana cost `mana` has it, or `None` if it can't have
/// it: a card without a mana cost gets no keyword with a cost equal to that.
pub(crate) fn with_card_cost(a: &AbilityAST, mana: Option<&ManaCostDSL>) -> Option<AbilityAST> {
    match a {
        AbilityAST::Keyword(k) if open_cost(k) => filled(k, mana).map(AbilityAST::Keyword),
        _ => Some(a.clone()),
    }
}

/// REQ-ING-008. [`super::check_instance`] for a keyword that an effect gives, whose cost can be the
/// mana cost of the card that gets it.
pub(crate) fn check_granted(k: &KeywordInstanceAST) -> Result<(), String> {
    if !open_cost(k) {
        return super::check_instance(k);
    }
    let any = ManaCostDSL::parse("{1}").ok();
    let k = filled(k, any.as_ref()).ok_or_else(|| {
        format!(
            "keyword {}: parameter {FLAG} is true, in place of cost",
            k.keyword
        )
    })?;
    super::check_instance(&k)
}
